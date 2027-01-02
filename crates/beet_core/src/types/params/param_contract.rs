//! [`ParamContract`]: what a consumer reads off a request, one
//! [`ParamField`] per param.
//!
//! One declaration serves every consumer, so none can disagree: the resolver
//! ([`ParamContract::resolver`]), which is also validation, `--help`, the
//! strict refusal and completion, a generated form over
//! [`struct_schema`](ParamContract::struct_schema), and an agent tool's JSON
//! Schema exported from that same struct.
//!
//! A reflected params type declares its contract by its fields
//! ([`ParamContract::of`]): each field a param named by the field, its schema
//! the field type's, an `Option` optional, a `bool`, list or map defaulting
//! to its empty form, and a nested struct a dotted group (`--markdown.frontmatter`)
//! unless marked [`ParamOptions::flatten`], which lifts its fields into the
//! parent's keys.
//!
//! A field marked [`ParamOptions::path`] is a path param, a segment of the
//! route's path rather than a flag: its type decides which segment
//! ([`ParamField::path`]), and the route's pattern, the resolution, `--help`
//! and the strict refusal all read that one declaration.
//!
//! A contract may also pin values ([`ParamContract::with_pin`]): a path the
//! request can never set, at, beneath or above it, which resolution writes
//! after its defaults, ie a route adapter fixing a document field its inline
//! props give.

use super::decode;
use super::decode::Target;
use crate::prelude::*;
use alloc::sync::Arc;
use bevy::reflect::NamedField;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use core::any::TypeId;

/// What a consumer reads off a request: its params, each declared once, see
/// the [module](self) docs.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParamContract {
	/// Each param, in declaration order.
	fields: Vec<ParamField>,
	/// Each pinned value, in declaration order.
	pins: Vec<ParamPin>,
	/// The Rust type each named schema in a param's schema stands for, so a
	/// leaf declared from data reads its authored spelling, ie a color's hex.
	named: Vec<(SchemaRef, ParamType)>,
}

/// A value a [`ParamContract`] fixes: the request can never set it, at,
/// beneath or above its path, and resolution writes it after the defaults.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ParamPin {
	/// Where the value lands in the resolved value, in field names.
	pub path: Vec<SmolStr>,
	/// The pinned value.
	pub value: Value,
}

/// One param of a [`ParamContract`]: a key, its aliases, its field schema and,
/// for a reflected declaration, the type it reads into.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamField {
	/// The key (a field name, snake case), schema, whether required,
	/// its default and description. Shared, since each route holds every
	/// param of the middleware above it.
	field: Arc<NamedFieldSchema>,
	/// Where the param lands in the resolved value: `[key]`, or the path
	/// through each flattened group above it, ie `[markdown, frontmatter]`.
	target: Vec<SmolStr>,
	/// A single character alias, ie the `f` of `-f`.
	short: Option<char>,
	/// The reflected type the param reads into, `Option` included, absent for
	/// a param declared from data.
	leaf: Option<ParamType>,
	/// The segment a path param captures, absent for a flag.
	path: Option<PathPatternModifier>,
}

/// The reflected type a [`ParamField`] reads into, compared by type, so a
/// field is as cheap to build and compare as its name.
#[derive(Clone, Copy)]
pub struct ParamType(pub &'static TypeInfo);

impl core::fmt::Debug for ParamType {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.0.type_path())
	}
}

impl PartialEq for ParamType {
	fn eq(&self, other: &Self) -> bool { self.0.type_id() == other.0.type_id() }
}

/// How a reflected params field is declared, as a reflect attribute on the
/// field: `#[reflect(@ParamOptions::short('f'))]`.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
pub struct ParamOptions {
	/// The description, by default the field's doc comment.
	description: Option<String>,
	/// A single character alias, ie the `r` of `-r`.
	short: Option<char>,
	/// Whether a nested struct's fields are lifted into the parent's keys
	/// rather than read as a dotted group.
	flatten: bool,
	/// Whether the field is a segment of the route's path rather than a flag.
	path: bool,
	/// Whether a path param takes every remaining segment joined by `/` as
	/// its one value.
	rest: bool,
}

impl ParamOptions {
	/// Options with only a description.
	pub fn desc(description: impl Into<String>) -> Self {
		Self {
			description: Some(description.into()),
			..default()
		}
	}

	/// Options with a description and a short alias.
	pub fn desc_and_short(description: impl Into<String>, short: char) -> Self {
		Self {
			description: Some(description.into()),
			short: Some(short),
			..default()
		}
	}

	/// Options with only a short alias.
	pub fn short(short: char) -> Self {
		Self {
			short: Some(short),
			..default()
		}
	}

	/// A nested struct whose fields are the parent's own keys, ie
	/// `--frontmatter` rather than `--markdown.frontmatter`.
	pub fn flatten() -> Self {
		Self {
			flatten: true,
			..default()
		}
	}

	/// A path param, the segment its type decides, see [`ParamField::path`].
	pub fn path() -> Self {
		Self {
			path: true,
			..default()
		}
	}

	/// A path param taking every remaining segment, joined by `/` as its one
	/// value, ie a package's directory or a url.
	pub fn rest() -> Self {
		Self {
			path: true,
			rest: true,
			..default()
		}
	}

	/// The options a reflected field declares, its doc comment describing it
	/// where the attribute does not.
	fn of_field(field: &NamedField) -> Self {
		#[allow(unused_mut)]
		let mut options = field.get_attribute::<Self>().cloned().unwrap_or_default();
		// wrapped doc lines joined into the one line a help row holds
		#[cfg(feature = "bevy_reflect_documentation")]
		if options.description.is_none() {
			options.description = field.docs().map(|docs| {
				docs.split_whitespace().collect::<Vec<_>>().join(" ")
			});
		}
		options
	}
}

impl ParamContract {
	/// The key no declaration may take: the CLI's `--body`, which the
	/// transport lifts out as the request body.
	pub const RESERVED: &'static [&'static str] = &["body"];

	/// The contract of `fields`, in order.
	pub fn new(fields: impl IntoIterator<Item = ParamField>) -> Self {
		Self {
			fields: fields.into_iter().collect(),
			pins: Vec::new(),
			named: Vec::new(),
		}
	}

	/// This contract reading each named schema in its params' schemas that
	/// stands for a Rust type ([`ValueSchema::named_type`]) by that type's
	/// [`LiteralParser`], so `--accent=#ff8800` reads a color field declared
	/// from data, the text kept as the resolved value. A param whose own
	/// schema names one reads into it, so `--help` writes its hint.
	pub fn with_named_types(
		mut self,
		types: &bevy::reflect::TypeRegistry,
	) -> Self {
		let mut named = Vec::new();
		for field in &mut self.fields {
			Self::collect_named(field.schema(), types, &mut named);
			if field.leaf.is_none() {
				field.leaf = field.schema().named_type(types).map(ParamType);
			}
		}
		self.named = named;
		self
	}

	/// Each named schema at or beneath `schema` standing for a Rust type.
	fn collect_named(
		schema: &ValueSchema,
		types: &bevy::reflect::TypeRegistry,
		named: &mut Vec<(SchemaRef, ParamType)>,
	) {
		match schema.through_optional() {
			ValueSchema::Ref(schema_ref) => {
				if let Some(info) = schema.named_type(types)
					&& !named.iter().any(|(held, _)| held == schema_ref)
				{
					named.push((schema_ref.clone(), ParamType(info)));
				}
			}
			ValueSchema::Struct(schema) => {
				for field in &schema.fields {
					Self::collect_named(&field.schema, types, named);
				}
			}
			ValueSchema::List(list) => {
				Self::collect_named(&list.item, types, named)
			}
			ValueSchema::Map(MapSchema::Uniform { value }) => {
				Self::collect_named(value, types, named)
			}
			_ => {}
		}
	}

	/// The Rust type the named `schema` stands for, seen through
	/// `Optional`, where [`with_named_types`](Self::with_named_types) found
	/// one.
	pub fn named_type(
		&self,
		schema: &ValueSchema,
	) -> Option<&'static TypeInfo> {
		match schema.through_optional() {
			ValueSchema::Ref(schema_ref) => self
				.named
				.iter()
				.find(|(held, _)| held == schema_ref)
				.map(|(_, info)| info.0),
			_ => None,
		}
	}

	/// This contract pinning `value` at `path`, in field names.
	pub fn with_pin(
		mut self,
		path: impl IntoIterator<Item = impl Into<SmolStr>>,
		value: impl Into<Value>,
	) -> Self {
		self.pins.push(ParamPin {
			path: path.into_iter().map(Into::into).collect(),
			value: value.into(),
		});
		self
	}

	/// Each pinned value, in declaration order.
	pub fn pins(&self) -> &[ParamPin] { &self.pins }

	/// The pin the dotted request `key` reaches, at, beneath or above it,
	/// matched segment by segment through each field's name, flag spelling
	/// or short alias.
	pub fn pinned(&self, key: &str) -> Option<&ParamPin> {
		let mut segments = key.split('.');
		let root = segments.next().unwrap_or_default();
		let path = match self.find(root) {
			Some(field) => field
				.target()
				.iter()
				.map(SmolStr::as_str)
				.chain(segments)
				.collect::<Vec<_>>(),
			None => key.split('.').collect(),
		};
		self.pins.iter().find(|pin| {
			pin.path.iter().zip(&path).all(|(pinned, segment)| {
				field_name_ext::same_key(pinned, segment)
			})
		})
	}

	/// The contract a reflected params struct declares, see the
	/// [module](self) docs.
	///
	/// ## Errors
	///
	/// Errors when `T` is not a struct, a field name is not a field name (item
	/// 312's grammar), a key is reserved or declared twice, or a flattened
	/// field is not a struct.
	pub fn of<T: Typed>() -> Result<Self> { Self::of_info(T::type_info()) }

	/// [`of`](Self::of) for the struct `info` describes.
	pub fn of_info(info: &'static TypeInfo) -> Result<Self> {
		let mut contract = Self::default();
		contract.add_struct(info, &[])?;
		contract.xok()
	}

	/// Add each field of the struct `info`, landing under `prefix`.
	fn add_struct(
		&mut self,
		info: &'static TypeInfo,
		prefix: &[SmolStr],
	) -> Result {
		let TypeInfo::Struct(info) = info else {
			bevybail!(
				"`{}` is no params type, only a struct is",
				info.type_path()
			);
		};
		for field in info.iter() {
			let options = ParamOptions::of_field(field);
			let name = ParamField::reflected_name(field.name());
			let mut target = prefix.to_vec();
			target.push(name.clone());
			match (options.flatten, field.type_info()) {
				(true, Some(nested)) => self.add_struct(nested, &target)?,
				(true, None) => bevybail!(
					"`{name}` is flattened but `{}` has no type info",
					field.type_path()
				),
				(false, _) => {
					self.push(ParamField::reflected(field, &options, target)?)?
				}
			}
		}
		Ok(())
	}

	/// The key every token after a CLI `--` lands under, which a param takes
	/// only as the list of strings it is.
	pub const NESTED_ARGS: &'static str = "nested_args";

	/// Add `field`, refusing a reserved key or a second declaration of one.
	pub fn push(&mut self, field: ParamField) -> Result {
		let key = field.key();
		if Self::RESERVED.contains(&key) {
			bevybail!(
				"`{key}` is reserved for the transport, no param may take it"
			);
		}
		if key == Self::NESTED_ARGS
			&& *field.schema() != ValueSchema::of::<Vec<String>>()
		{
			bevybail!(
				"`{key}` is the tokens after a CLI `--`, a param takes it only as `Vec<String>`"
			);
		}
		if self.fields.iter().any(|other| other.key() == key) {
			bevybail!("{} is declared twice", field.spelling());
		}
		self.fields.push(field);
		Ok(())
	}

	/// This contract with `other`'s fields and pins after its own.
	pub fn with(mut self, other: Self) -> Result<Self> {
		for field in other.fields {
			self.push(field)?;
		}
		self.pins.extend(other.pins);
		self.named.extend(other.named);
		self.xok()
	}

	/// Mark the param `name` names, if any, as captured from the path under
	/// `modifier`, see [`ParamField::with_path`].
	///
	/// ## Errors
	///
	/// Errors where `name` reaches a pin, which no request may set, or the
	/// param cannot be read from such a capture, see
	/// [`ParamField::assert_captured`].
	pub fn capture(
		&mut self,
		name: &str,
		modifier: PathPatternModifier,
	) -> Result {
		if self.pinned(name).is_some() {
			bevybail!(
				"`{name}` is pinned to its inline value, so the path cannot capture it"
			);
		}
		for field in &mut self.fields {
			if field.matches(name) {
				field.assert_captured(modifier)?;
				*field = field.clone().with_path(modifier);
			}
		}
		Ok(())
	}

	/// Each param, in declaration order.
	pub fn fields(&self) -> &[ParamField] { &self.fields }

	/// The param a request key names, by its name, its flag spelling or its
	/// short alias.
	pub fn find(&self, key: &str) -> Option<&ParamField> {
		self.fields.iter().find(|field| field.matches(key))
	}

	/// Whether the root of the dotted request `key` names a param here, or
	/// a pin, which the request names to be refused rather than unknown.
	pub fn declares(&self, key: &str) -> bool {
		self.find(key.split('.').next().unwrap_or_default())
			.is_some()
			|| self.pinned(key).is_some()
	}

	/// The params as one struct, each field keyed by its name: what a
	/// generated form edits and an agent tool's arguments are.
	pub fn struct_schema(&self) -> StructSchema {
		StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: self
				.fields
				.iter()
				.map(|field| field.field().clone())
				.collect(),
		}
	}
}

impl ParamField {
	/// A param declared from data: `field`'s key, schema, requiredness,
	/// default and description.
	///
	/// ## Errors
	///
	/// Errors when the key is not a field name, see [`field_name_ext`].
	pub fn new(field: NamedFieldSchema) -> Result<Self> {
		field_name_ext::assert_valid(&field.key)?;
		Self {
			target: vec![field.key.clone()],
			field: field.into(),
			short: None,
			leaf: None,
			path: None,
		}
		.xok()
	}

	/// A param `name` of the reflected type `T`, declared as a field of a
	/// reflected params struct would be.
	///
	/// ## Errors
	///
	/// Errors when `name` is not a field name.
	pub fn of_type<T: Typed>(name: &str) -> Result<Self> {
		field_name_ext::assert_valid(name)?;
		let info = T::type_info();
		Self {
			field: Self::reflected_schema(name, info).into(),
			target: vec![name.into()],
			short: None,
			leaf: Some(ParamType(info)),
			path: None,
		}
		.xok()
	}

	/// A param `name` a request may omit, of the reflected type `info`, an
	/// `Option` declared as the type it holds: one whose absence leaves
	/// whatever it lands in as it was, ie a launch param bound into a field.
	///
	/// ## Errors
	///
	/// Errors when `name` is not a field name.
	pub fn optional_of_info(
		name: &str,
		info: &'static TypeInfo,
	) -> Result<Self> {
		field_name_ext::assert_valid(name)?;
		let info = reflect_ext::option_some_inner(info).unwrap_or(info);
		let mut field = Self::reflected_schema(name, info);
		field.required = false;
		field.on_missing = None;
		Self {
			field: field.into(),
			target: vec![name.into()],
			short: None,
			leaf: Some(ParamType(info)),
			path: None,
		}
		.xok()
	}

	/// The text a segment named `name` captures under `modifier`, what a
	/// capture no param declares is read as.
	pub fn of_capture(name: &str, modifier: PathPatternModifier) -> Self {
		let info = match modifier.is_optional() {
			true => Option::<String>::type_info(),
			false => String::type_info(),
		};
		Self {
			field: Self::reflected_schema(name, info).into(),
			target: vec![name.into()],
			short: None,
			leaf: Some(ParamType(info)),
			path: Some(modifier),
		}
	}

	/// The param a reflected struct's `field` declares, landing at `target`.
	fn reflected(
		field: &NamedField,
		options: &ParamOptions,
		target: Vec<SmolStr>,
	) -> Result<Self> {
		let name = Self::reflected_name(field.name());
		field_name_ext::assert_valid(&name).map_err(|err| {
			bevyhow!("a params field refuses at declaration: {err}")
		})?;
		let mut schema = match field.type_info() {
			Some(info) => Self::reflected_schema(&name, info),
			None => NamedFieldSchema::new(name.clone(), ValueSchema::Any),
		};
		if let Some(description) = &options.description {
			schema.description = Some(description.into());
		}
		let path = match options.path {
			true => Some(Self::path_modifier(&mut schema, options)?),
			false => None,
		};
		let param = Self {
			field: schema.into(),
			target,
			short: options.short,
			leaf: field.type_info().map(ParamType),
			path,
		};
		if let Some(modifier) = path {
			param.assert_captured(modifier)?;
		}
		param.xok()
	}

	/// The segment a path param of `field`'s type captures, `field` left
	/// with no default: what satisfies a path param is the route's match,
	/// never an empty form.
	fn path_modifier(
		field: &mut NamedFieldSchema,
		options: &ParamOptions,
	) -> Result<PathPatternModifier> {
		let optional = matches!(field.schema, ValueSchema::Optional(_));
		let is_list =
			matches!(field.schema.through_optional(), ValueSchema::List(_));
		if options.rest && is_list {
			bevybail!(
				"path param `{}` takes the rest of the path as one value, so its type is no list",
				field.key
			);
		}
		if let Some(short) = options.short {
			bevybail!(
				"path param `{}` is positional, so it has no `-{short}`",
				field.key
			);
		}
		field.on_missing = None;
		PathPatternModifier::capture(options.rest || is_list, optional).xok()
	}

	/// A reflected field name, a raw identifier's `r#` dropped.
	fn reflected_name(name: &str) -> SmolStr {
		name.strip_prefix("r#").unwrap_or(name).into()
	}

	/// The field schema of a reflected param `name` of the type `info`: an
	/// `Option` optional, and every struct field at any depth with an empty
	/// form (a `bool`, list or map) defaulting to it.
	fn reflected_schema(
		name: &str,
		info: &'static TypeInfo,
	) -> NamedFieldSchema {
		let mut schema = Self::param_schema(info);
		schema.fill_empty_defaults();
		let optional = reflect_ext::option_some_inner(info).is_some();
		let mut field = NamedFieldSchema::new(name, schema);
		field.required = !optional;
		if !optional && let Some(empty) = field.schema.empty_form() {
			field.on_missing = Some(OnMissing::Default(empty));
		}
		field
	}

	/// The schema a param of the type `info` reads by: a type its
	/// [`LiteralParser`] reads from text with a hint, an authored form like a
	/// date or a url, is a string; a list is a list of its items as params
	/// read them; anything else as reflected.
	fn param_schema(info: &'static TypeInfo) -> ValueSchema {
		let hinted = LiteralParser::get(info.type_id())
			.is_some_and(|parser| parser.hint().is_some());
		if hinted {
			return ValueSchema::String(default());
		}
		if let Some(inner) = reflect_ext::option_some_inner(info) {
			return ValueSchema::Optional(Box::new(Self::param_schema(inner)));
		}
		match info {
			TypeInfo::List(list) => ValueSchema::List(ListSchema {
				item: Box::new(match list.item_info() {
					Some(item) => Self::param_schema(item),
					None => ValueSchema::Any,
				}),
				..default()
			}),
			_ => ValueSchema::from_type_info(info),
		}
	}

	/// This param with a short alias.
	pub fn with_short(mut self, short: char) -> Self {
		self.short = Some(short);
		self
	}

	/// This param captured from the path under `modifier` rather than read
	/// off a flag.
	pub fn with_path(mut self, modifier: PathPatternModifier) -> Self {
		self.path = Some(modifier);
		self.short = None;
		self
	}

	/// Refuse a capture under `modifier` this param's value cannot be read
	/// from.
	///
	/// ## Errors
	///
	/// Errors where a segment supplies no value of its type, ie a struct or a
	/// list under `:name`, every remaining one does not, ie a number under
	/// `*name`, or an optional capture would leave a required param out.
	pub fn assert_captured(&self, modifier: PathPatternModifier) -> Result {
		let flag = self.flag();
		let target = self.decode_target(&flag);
		if modifier.is_optional() && self.is_required() {
			bevybail!(
				"`{}` is required, and `{}` may capture nothing",
				self.key(),
				modifier.annotate(&flag)
			);
		}
		if target.reads_capture(modifier) {
			return Ok(());
		}
		// what the param can be read from instead, if anything
		let other = PathPatternModifier::capture(
			!modifier.is_greedy(),
			modifier.is_optional(),
		);
		bevybail!(
			"`{}` is {}, which `{}` cannot supply{}",
			self.key(),
			self.kind(),
			modifier.annotate(&flag),
			match target.reads_capture(other) {
				true => format!(", capture it as `{}`", other.annotate(&flag)),
				false => ", nor can any segment of a path".into(),
			}
		)
	}

	/// The segments this path param captures `value` from, the inverse of its
	/// capture: an item each for a list, the text split at each `/` for one
	/// read whole from every remaining segment, else the text. None for a
	/// null or an empty text.
	///
	/// ## Errors
	///
	/// Errors where `value` is not of the param's type.
	pub fn segments(&self, value: Value) -> Result<Vec<SmolStr>> {
		let flag = self.flag();
		let target = self.decode_target(&flag);
		let value = decode::typed(value, target)
			.map_err(|reason| bevyhow!("{reason}"))?;
		match (target.unwrap().schema, &value) {
			(_, Value::Null) => Vec::new(),
			(ValueSchema::List(list), Value::List(items))
				if !self.is_rest() =>
			{
				let item = target.unwrap().item(list);
				items
					.iter()
					.map(|value| item.text(value))
					.filter(|segment| !segment.is_empty())
					.collect()
			}
			(_, value) => {
				PathCapture::split(&target.text(value), self.is_rest())
			}
		}
		.xok()
	}

	/// What a decode of this param reads into, `flag` its spelling.
	fn decode_target<'a>(&'a self, flag: &'a str) -> Target<'a> {
		Target {
			schema: self.schema(),
			info: self.leaf(),
			path: flag,
		}
	}

	/// This param defaulting to `value` when absent.
	pub fn with_default(mut self, value: impl Into<Value>) -> Self {
		Arc::make_mut(&mut self.field).on_missing =
			Some(OnMissing::Default(value.into()));
		self
	}

	/// This param described.
	pub fn with_description(mut self, description: impl Into<SmolStr>) -> Self {
		Arc::make_mut(&mut self.field).description = Some(description.into());
		self
	}

	/// The key, a field name, ie `help_format`.
	pub fn key(&self) -> &str { &self.field.key }

	/// The key in its flag spelling, ie `help-format`.
	pub fn flag(&self) -> SmolStr { field_name_ext::flag(&self.field.key) }

	/// The short alias, ie the `f` of `-f`.
	pub fn short(&self) -> Option<char> { self.short }

	/// The segment of the route's path this param captures, `None` for a
	/// flag:
	///
	/// | type | segment | value |
	/// | --- | --- | --- |
	/// | `T` | `:name` | one segment |
	/// | `Option<T>` | `:name?` | one segment or none |
	/// | `Vec<T>` | `*name` | one or more segments, an item each |
	/// | `Option<Vec<T>>` | `*name?` | zero or more segments, an item each |
	/// | `T`, [`rest`](ParamOptions::rest) | `*name` | one or more segments joined by `/` |
	/// | `Option<T>`, [`rest`](ParamOptions::rest) | `*name?` | the same, or none |
	pub fn path(&self) -> Option<PathPatternModifier> { self.path }

	/// Whether this is a path param reading every remaining segment as one
	/// value joined by `/`, see [`ParamOptions::rest`].
	pub fn is_rest(&self) -> bool {
		self.path.is_some_and(|path| path.is_greedy())
			&& !matches!(self.schema().through_optional(), ValueSchema::List(_))
	}

	/// How a caller names the param: a flag's `` `--out-dir` ``, a path
	/// param's segment `` `*package` ``.
	pub fn spelling(&self) -> String {
		match self.path {
			Some(path) => format!("`{}`", path.annotate(&self.flag())),
			None => format!("`--{}`", self.flag()),
		}
	}

	/// The field schema: the key, schema, requiredness, default and
	/// description.
	pub fn field(&self) -> &NamedFieldSchema { &self.field }

	/// The value schema.
	pub fn schema(&self) -> &ValueSchema { &self.field.schema }

	/// The description, by default a reflected field's doc comment.
	pub fn description(&self) -> Option<&str> {
		self.field.description.as_deref()
	}

	/// The default an absent param takes, if any.
	pub fn default_value(&self) -> Option<&Value> {
		match &self.field.on_missing {
			Some(OnMissing::Default(value)) => Some(value),
			_ => None,
		}
	}

	/// Whether a request must supply the param: required by its schema, with
	/// no default to take in its place.
	pub fn is_required(&self) -> bool {
		self.field.required && self.default_value().is_none()
	}

	/// Where the param lands in the resolved value.
	pub fn target(&self) -> &[SmolStr] { &self.target }

	/// The reflected type the param reads into, `Option` included.
	pub fn leaf(&self) -> Option<&'static TypeInfo> {
		self.leaf.map(|leaf| leaf.0)
	}

	/// The reflected type with any `Option` seen through.
	pub fn leaf_inner(&self) -> Option<&'static TypeInfo> {
		self.leaf()
			.map(|info| reflect_ext::option_some_inner(info).unwrap_or(info))
	}

	/// The type id of [`leaf_inner`](Self::leaf_inner).
	pub fn leaf_type_id(&self) -> Option<TypeId> {
		self.leaf_inner().map(TypeInfo::type_id)
	}

	/// The params of a dotted group, each keyed by its own name and landing
	/// beneath this one, ie `primary` of `--theme.primary`; empty for a
	/// leaf, which a struct spelled as text ([`LiteralParser`]) is.
	pub fn members(&self) -> Vec<ParamField> {
		let Some(TypeInfo::Struct(info)) = self.leaf_inner() else {
			return Vec::new();
		};
		if LiteralParser::get(info.type_id()).is_some() {
			return Vec::new();
		}
		info.iter()
			.filter_map(|field| {
				let mut target = self.target.clone();
				target.push(Self::reflected_name(field.name()));
				Self::reflected(field, &ParamOptions::of_field(field), target)
					.ok()
			})
			.collect()
	}

	/// How the param is written, as `--help` names it: its type's authored
	/// hint (`a YYYY-MM-DD date`), a unit enum's variants, a list of them
	/// repeated, else its type's short name (`u16`), else its schema's kind.
	pub fn kind(&self) -> SmolStr {
		let leaf = self.leaf_inner();
		if let Some(hint) = leaf
			.and_then(|info| LiteralParser::get(info.type_id()))
			.and_then(|parser| parser.hint())
		{
			return hint.into();
		}
		let schema = self.schema().through_optional();
		if let Some(variants) = Self::unit_variants(schema) {
			return format!("one of: {variants}").into();
		}
		if let ValueSchema::List(list) = schema
			&& let Some(variants) = Self::unit_variants(&list.item)
		{
			return format!("each one of: {variants}").into();
		}
		match leaf {
			Some(info) => info.type_path_table().short_path().into(),
			None => schema.to_string().to_lowercase().into(),
		}
	}

	/// A unit enum's variants, comma separated, `None` for any other schema.
	fn unit_variants(schema: &ValueSchema) -> Option<String> {
		let ValueSchema::Enum(schema) = schema else {
			return None;
		};
		(!schema.variants.is_empty()
			&& schema
				.variants
				.iter()
				.all(|variant| variant.payload.is_none()))
		.then(|| {
			schema
				.variants
				.iter()
				.map(|variant| variant.name.as_str())
				.collect::<Vec<_>>()
				.join(", ")
		})
	}

	/// The param on one line as `--help` lists it: its
	/// [`spelling`](Self::spelling), alias, kind and description, ie
	/// ``--port`, `-p` (u16): The port to listen on.``
	pub fn summary(&self) -> String {
		let short = self
			.short
			.map(|short| format!(", `-{short}`"))
			.unwrap_or_default();
		let head = format!("{}{short} ({})", self.spelling(), self.kind());
		match self.description() {
			Some(description) => format!("{head}: {description}"),
			None => head,
		}
	}

	/// Whether `other` declares the same param: read from the same place,
	/// equal schemas, and equal reflected types where both have one, so two
	/// opaque types are two params however alike their schemas.
	pub fn same_declaration(&self, other: &Self) -> bool {
		self.path == other.path
			&& self.schema() == other.schema()
			&& match (self.leaf_type_id(), other.leaf_type_id()) {
				(Some(left), Some(right)) => left == right,
				_ => true,
			}
	}

	/// Whether the request `key` names this param: its name, its flag
	/// spelling or its short alias.
	pub fn matches(&self, key: &str) -> bool {
		field_name_ext::same_key(&self.field.key, key)
			|| self.short.is_some_and(|short| {
				let mut chars = key.chars();
				chars.next() == Some(short) && chars.next().is_none()
			})
	}
}

impl ValueSchema {
	/// The empty form of a schema that has one, a param absent from a request
	/// reading as it: `false`, `[]`, `{}`, and a struct whose every required
	/// field has one.
	pub fn empty_form(&self) -> Option<Value> {
		match self {
			Self::Bool(_) => Some(Value::Bool(false)),
			Self::List(_) => Some(Value::list()),
			Self::Map(_) => Some(Value::map()),
			Self::Struct(schema) => schema
				.fields
				.iter()
				.filter(|field| field.required)
				.map(|field| {
					let value = match &field.on_missing {
						Some(OnMissing::Default(value)) => Some(value.clone()),
						_ => field.schema.empty_form(),
					}?;
					Some((field.key.clone(), value))
				})
				.collect::<Option<Map>>()
				.map(Value::Map),
			_ => None,
		}
	}

	/// Give every required struct field at any depth with an
	/// [`empty_form`](Self::empty_form) and no default that form as its
	/// default.
	fn fill_empty_defaults(&mut self) {
		match self {
			Self::Struct(schema) => {
				for field in &mut schema.fields {
					field.schema.fill_empty_defaults();
					if field.required
						&& field.on_missing.is_none()
						&& let Some(empty) = field.schema.empty_form()
					{
						field.on_missing = Some(OnMissing::Default(empty));
					}
				}
			}
			Self::Optional(inner) => inner.fill_empty_defaults(),
			Self::List(list) => list.item.fill_empty_defaults(),
			Self::Map(MapSchema::Uniform { value }) => {
				value.fill_empty_defaults()
			}
			_ => {}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Inner {
		depth: u32,
		deep: bool,
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Outer {
		name: String,
		#[reflect(@ParamOptions::short('v'))]
		verbose: bool,
		tags: Vec<String>,
		limit: Option<u32>,
		inner: Inner,
		#[reflect(@ParamOptions::flatten())]
		lifted: Inner2,
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Inner2 {
		frontmatter: bool,
	}

	/// A reflected struct declares each field, a nested struct a dotted group
	/// and a flattened one its fields at the parent's keys.
	#[crate::test]
	fn declares_by_reflection() {
		let contract = ParamContract::of::<Outer>().unwrap();
		contract
			.fields()
			.iter()
			.map(ParamField::key)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"name",
				"verbose",
				"tags",
				"limit",
				"inner",
				"frontmatter",
			]);
		contract
			.find("frontmatter")
			.unwrap()
			.target()
			.xpect_eq(&[SmolStr::new("lifted"), SmolStr::new("frontmatter")]);
		contract.find("-v").xpect_none();
		contract.find("v").unwrap().key().xpect_eq("verbose");
		// required exactly where there is no empty form or option
		contract
			.fields()
			.iter()
			.filter(|field| field.is_required())
			.map(ParamField::key)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["name", "inner"]);
	}

	/// A field name that is not snake case refuses at declaration.
	#[crate::test]
	fn refuses_an_invalid_name() {
		#[derive(Reflect)]
		#[allow(dead_code, non_snake_case)]
		struct Camel {
			stemAt: u32,
		}
		ParamContract::of::<Camel>()
			.unwrap_err()
			.to_string()
			.xpect_contains("`stemAt` is not a field name")
			.xpect_contains("`stem_at`");
	}

	/// A path param of a type no segment supplies is refused as it is
	/// declared, and a capture is as its param's type can be read from.
	#[crate::test]
	fn a_capture_supplies_what_its_type_reads() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Card {
			title: String,
			count: u32,
			tags: Vec<String>,
			accent: Accent,
			since: Option<Duration>,
		}
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Accent {
			hue: f32,
		}
		let contract = ParamContract::of::<Card>().unwrap();
		let capture = |name: &str, modifier: PathPatternModifier| {
			contract.clone().capture(name, modifier)
		};
		use PathPatternModifier::*;
		for (name, modifier) in [
			("title", Required),
			("title", OneOrMore),
			("count", Required),
			("tags", OneOrMore),
			("tags", ZeroOrMore),
			("since", Optional),
		] {
			capture(name, modifier).unwrap();
		}
		for (name, modifier, reason) in [
			("count", OneOrMore, "capture it as `:count`"),
			("tags", Required, "capture it as `*tags`"),
			("accent", Required, "nor can any segment"),
			("title", Optional, "`title` is required"),
		] {
			capture(name, modifier)
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}

		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Path {
			#[reflect(@ParamOptions::path())]
			accent: Accent,
		}
		ParamContract::of::<Path>()
			.unwrap_err()
			.to_string()
			.xpect_contains("which `:accent` cannot supply");
	}

	/// A value written as segments is what capturing them reads.
	#[crate::test]
	fn segments_round_trip() {
		let segments =
			|modifier: PathPatternModifier, field: ParamField, value: Value| {
				let field = field.with_path(modifier);
				let segments = field.segments(value.clone()).unwrap();
				let mut captures = PathCaptures::default();
				captures.push(field.key(), segments.clone());
				let contract = ParamContract::new([field.clone()]);
				contract
					.resolver()
					.with_captures(&captures)
					.resolve(&default())
					.unwrap()
					.value
					.get(field.key())
					.unwrap()
					.xpect_eq(value);
				segments.iter().map(SmolStr::to_string).collect::<Vec<_>>()
			};
		use PathPatternModifier::*;
		let count = ParamField::of_type::<u32>("count").unwrap();
		segments(Required, count, value!(4)).xpect_eq(vec!["4"]);
		let tags = ParamField::of_type::<Vec<String>>("tags").unwrap();
		segments(OneOrMore, tags, value!(["a/b", "c"]))
			.xpect_eq(vec!["a/b", "c"]);
		let target = ParamField::of_type::<String>("target").unwrap();
		segments(OneOrMore, target.clone(), value!("a/b"))
			.xpect_eq(vec!["a", "b"]);
		segments(OneOrMore, target, value!("http://a.example/b"))
			.xpect_eq(vec!["http://a.example/b"]);
	}

	/// The `--` tail is a list of strings.
	#[crate::test]
	fn nested_args_is_a_list_of_strings() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Tail {
			nested_args: Vec<String>,
		}
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Wrong {
			nested_args: String,
		}
		ParamContract::of::<Tail>().unwrap();
		ParamContract::of::<Wrong>()
			.unwrap_err()
			.to_string()
			.xpect_contains("only as `Vec<String>`");
	}

	/// `body` is the transport's.
	#[crate::test]
	fn refuses_a_reserved_key() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Body {
			body: String,
		}
		ParamContract::of::<Body>()
			.unwrap_err()
			.to_string()
			.xpect_contains("reserved");
	}
}
