//! [`RouteInputs`]: what a caller supplies a route.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a caller supplies a route, the one projection of its declared params
/// that a generated route form edits and an agent tool describes, so neither
/// disagrees with its `--help`: the route's own params less those pinned,
/// and an argument per dynamic segment after its static prefix, the path a
/// caller names it by, typed as the action's path param is and a string for
/// one the scene alone names.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let inputs = RouteInputs::new(
/// 	&ParamsPattern::default(),
/// 	&PathPattern::new("eval/build/*rubric").unwrap(),
/// 	"eval/build",
/// 	RequestParams::new(),
/// );
/// let request = inputs
/// 	.request(
/// 		value!({ "rubric": "a/b" }).as_map().unwrap().clone(),
/// 		ArgumentEncoding::Json,
/// 	)
/// 	.unwrap();
/// assert_eq!(request.parts().path_string(), "/eval/build/a/b");
/// ```
#[derive(Debug, Clone)]
pub struct RouteInputs {
	/// The route's static prefix, its path as a caller names it.
	prefix: SmolStr,
	/// The route's own params less those pinned, sorted by key.
	params: Vec<ParamField>,
	/// Each dynamic segment after the prefix.
	captures: Vec<RouteCapture>,
	/// The params sent with every call, which no argument may name.
	pinned: RequestParams,
	/// Whether the route takes any param, so an argument it does not declare
	/// is forwarded rather than refused.
	takes_any: bool,
}

/// A dynamic segment of a route after its static prefix: an argument filled
/// into the path.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteCapture {
	/// The segment's name, the argument's key.
	pub name: SmolStr,
	/// Whether the segment may be omitted.
	pub optional: bool,
	/// Whether it takes the rest of the path.
	pub greedy: bool,
	/// The path param reading it, its type and description, `None` for one
	/// the scene alone names, a string.
	pub param: Option<ParamField>,
}

/// How [`RouteInputs::request`] writes each argument as a param.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentEncoding {
	/// Each argument its JSON (`--key:=json`), lossless whatever it holds:
	/// how an agent tool's call forwards.
	Json,
	/// Each argument its text form where it has one, as a link reads
	/// ([`ParamContract::encode_from`]): how a form's submission addresses
	/// the route.
	Text,
}

impl RouteInputs {
	/// The inputs of the route declaring `params` at `path`, named by its
	/// static `prefix`, with `pinned` sent on every call.
	pub fn new(
		params: &ParamsPattern,
		path: &PathPattern,
		prefix: &str,
		pinned: RequestParams,
	) -> Self {
		let skip = prefix
			.split('/')
			.filter(|segment| !segment.is_empty())
			.count();
		Self {
			prefix: prefix.trim_matches('/').into(),
			params: params
				.own_flags()
				.filter(|param| {
					!pinned.iter().any(|entry| param.matches(&entry.key))
				})
				.cloned()
				.collect(),
			captures: path
				.iter()
				.skip(skip)
				.map(|segment| RouteCapture {
					name: segment.name().into(),
					optional: segment.modifier().is_optional(),
					greedy: segment.is_greedy(),
					param: params.path_param(segment.name()).cloned(),
				})
				.collect(),
			pinned,
			takes_any: params.takes_any(),
		}
	}

	/// The route's own params less those pinned, sorted by key.
	pub fn params(&self) -> &[ParamField] { &self.params }

	/// Each dynamic segment after the prefix.
	pub fn captures(&self) -> &[RouteCapture] { &self.captures }

	/// The params sent with every call.
	pub fn pinned(&self) -> &RequestParams { &self.pinned }

	/// The arguments as one struct: each param keyed by its name, required
	/// only where a call must supply it, and described by its doc line and,
	/// where its type is written some particular way, how; each capture as
	/// its path param declares it; any other key allowed where the route takes
	/// any param.
	pub fn schema(&self) -> StructSchema {
		StructSchema {
			allow_additional: self.takes_any,
			fields: self
				.params
				.iter()
				.map(Self::argument)
				.chain(self.captures.iter().map(RouteCapture::argument))
				.collect(),
			..default()
		}
	}

	/// One declared param as an argument.
	fn argument(param: &ParamField) -> NamedFieldSchema {
		let mut field = param.field().clone();
		field.required = param.is_required();
		if !field.required && !matches!(field.schema, ValueSchema::Optional(_))
		{
			field.schema = ValueSchema::Optional(Box::new(field.schema));
		}
		let kind = param.kind();
		let hint = param
			.leaf_inner()
			.and_then(|info| LiteralParser::get(info.type_id()))
			.and_then(|parser| parser.hint())
			.filter(|hint| *hint == kind.as_str());
		field.description = match (param.description(), hint) {
			(Some(description), Some(hint)) => {
				Some(format!("{description} ({hint})").into())
			}
			(Some(description), None) => Some(description.into()),
			(None, Some(hint)) => Some(hint.into()),
			(None, None) => None,
		};
		field
	}

	/// The `GET` request carrying `arguments`: each capture filled into the
	/// path, each other argument a param written by `encoding`, then the
	/// pinned params.
	///
	/// ## Errors
	///
	/// Errors, a bad request, when an argument names a pinned param, a
	/// required capture is missing or no value a path holds, or an argument
	/// names nothing the route takes.
	pub fn request(
		&self,
		mut arguments: Map,
		encoding: ArgumentEncoding,
	) -> Result<Request> {
		if let Some(key) = arguments.keys().find(|key| {
			self.pinned
				.iter()
				.any(|entry| field_name_ext::same_key(key, &entry.key))
		}) {
			return Err(Self::refuse(format!(
				"`{key}` is fixed for `{}` and cannot be chosen",
				self.prefix
			)));
		}
		let mut request = Request::get(format!("/{}", self.prefix));
		let mut path = request.path().clone();
		for capture in &self.captures {
			let segments = match arguments.shift_remove(capture.name.as_str()) {
				Some(value) => capture.segments(value).map_err(|err| {
					Self::refuse(format!(
						"`{}` of `{}`: {err}",
						capture.name, self.prefix
					))
				})?,
				None => Vec::new(),
			};
			if segments.is_empty() && !capture.optional {
				return Err(Self::refuse(format!(
					"`{}` needs the argument `{}`",
					self.prefix, capture.name
				)));
			}
			path.extend(segments);
		}
		request.request_parts_mut().url_mut().set_path(path);
		let params = request.request_parts_mut().params_mut();
		match encoding {
			ArgumentEncoding::Json => {
				for (key, value) in arguments.0 {
					self.assert_takes(&key)?;
					params.push(
						key,
						ParamInput::Json(value.to_json_string().into()),
					);
				}
			}
			ArgumentEncoding::Text => {
				let mut declared = Map::default();
				let mut undeclared = Vec::new();
				for (key, value) in arguments.0 {
					match self.params.iter().find(|param| param.matches(&key)) {
						Some(param) => Self::insert_at(
							&mut declared,
							param.target(),
							value,
						),
						None => {
							self.assert_takes(&key)?;
							undeclared.push((key, value));
						}
					}
				}
				params.extend(
					ParamContract::new(self.params.iter().cloned())
						.encode_from(&declared, &Map::default()),
				);
				for (key, value) in undeclared {
					params.push(
						key,
						ParamInput::Json(value.to_json_string().into()),
					);
				}
			}
		}
		params.extend(self.pinned.clone());
		request.xok()
	}

	/// The arguments `params` give the route, keyed by name: each param they
	/// set, read under its declaration, none filled by a default and a
	/// malformed one left out.
	pub fn arguments_of(&self, params: &RequestParams) -> Map {
		let contract = ParamContract::new(self.params.iter().cloned());
		let resolved = contract
			.resolver()
			.with_defaults(false)
			.with_complete(false)
			.resolve(params)
			.map(|resolution| resolution.value)
			.unwrap_or_default();
		self.params
			.iter()
			.filter_map(|param| {
				let (first, rest) = param.target().split_first()?;
				let mut value = resolved.0.get(first.as_str())?;
				for segment in rest {
					value = value.get(segment)?;
				}
				(SmolStr::from(param.key()), value.clone()).xsome()
			})
			.collect()
	}

	/// Refuse `key` unless the route declares it or takes any param.
	fn assert_takes(&self, key: &str) -> Result {
		match self.takes_any
			|| self.params.iter().any(|param| param.matches(key))
		{
			true => Ok(()),
			false => {
				Err(Self::refuse(format!("`{}` takes no `{key}`", self.prefix)))
			}
		}
	}

	/// A call's arguments refused, the caller's mistake.
	fn refuse(message: String) -> BevyError {
		HttpError::bad_request(message).into()
	}

	/// Set `value` at `path` of `map`, creating each parent.
	fn insert_at(map: &mut Map, path: &[SmolStr], value: Value) {
		let Some((last, parents)) = path.split_last() else {
			return;
		};
		let mut current = map;
		for segment in parents {
			current = match current
				.0
				.entry(segment.clone())
				.or_insert_with(Value::map)
			{
				Value::Map(map) => map,
				_ => return,
			};
		}
		current.insert(last.clone(), value);
	}
}

impl RouteCapture {
	/// The segments supplying `value`, a string's own where the scene alone
	/// names the capture.
	fn segments(&self, value: Value) -> Result<Vec<SmolStr>> {
		match (&self.param, value) {
			(_, Value::Null) => Vec::new().xok(),
			(Some(param), value) => param.segments(value),
			(None, Value::Str(text)) if self.greedy => text
				.split('/')
				.filter(|segment| !segment.is_empty())
				.map(SmolStr::from)
				.collect::<Vec<_>>()
				.xok(),
			(None, Value::Str(text)) => vec![text].xok(),
			(None, other) => bevybail!("expected a string, found {other}"),
		}
	}

	/// This capture as an argument.
	fn argument(&self) -> NamedFieldSchema {
		let is_list = self.greedy
			&& self.param.as_ref().is_some_and(|param| !param.is_rest());
		let what = match (self.greedy, is_list) {
			(true, true) => "each one path segment",
			(true, false) => "a path, its segments joined by `/`",
			(false, _) => "one path segment",
		};
		if let Some(param) = &self.param {
			let mut field = RouteInputs::argument(param);
			field.description = match &field.description {
				Some(description) => format!("{description} ({what})"),
				None => format!("The `{}`, {what}.", self.name),
			}
			.xmap(SmolStr::from)
			.xsome();
			return field;
		}
		let string = ValueSchema::String(default());
		let mut field = match self.optional {
			true => NamedFieldSchema::new(
				self.name.clone(),
				ValueSchema::Optional(Box::new(string)),
			)
			.optional(),
			false => NamedFieldSchema::new(self.name.clone(), string),
		};
		field.description =
			Some(format!("The `{}`, {what}.", self.name).into());
		field
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct Grade {
		/// The table to read.
		table_name: String,
		/// How many rows.
		limit: Option<u32>,
		/// Whether to dry run.
		dry: bool,
	}

	/// `Grade`'s params at `eval/grade/*rubric`, `table_name` pinned.
	fn inputs(takes_any: bool) -> RouteInputs {
		let declaration = ParamsDeclaration::new::<Grade, Grade>();
		let any = ParamsDeclaration::named("Any", [], takes_any);
		let pattern = ParamsPattern::from_declarations([
			(Entity::PLACEHOLDER, ParamsScope::Route, &declaration),
			(Entity::PLACEHOLDER, ParamsScope::Route, &any),
		])
		.unwrap();
		RouteInputs::new(
			&pattern,
			&PathPattern::new("eval/grade/*rubric").unwrap(),
			"eval/grade",
			RequestParams::parse_query("table_name=claims"),
		)
	}

	fn arguments(value: Value) -> Map { value.as_map().unwrap().clone() }

	#[beet_core::test]
	fn the_schema_is_the_unpinned_params_and_captures() {
		let schema = inputs(false).schema();
		schema
			.fields
			.iter()
			.map(|field| (field.key.to_string(), field.required))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("dry".into(), false),
				("limit".into(), false),
				("rubric".into(), true),
			]);
		schema.allow_additional.xpect_false();
		inputs(true).schema().allow_additional.xpect_true();
	}

	#[beet_core::test]
	fn json_arguments_are_lossless() {
		let request = inputs(false)
			.request(
				arguments(value!({ "rubric": "a/b", "limit": 5 })),
				ArgumentEncoding::Json,
			)
			.unwrap();
		request.parts().path_string().xpect_eq("/eval/grade/a/b");
		request
			.parts()
			.params()
			.to_query()
			.xpect_eq("limit:=5&table_name=claims");
	}

	#[beet_core::test]
	fn text_arguments_read_as_a_link() {
		inputs(false)
			.request(
				arguments(value!({ "rubric": "a", "limit": 5, "dry": true })),
				ArgumentEncoding::Text,
			)
			.unwrap()
			.parts()
			.params()
			.to_query()
			.xpect_eq("dry=true&limit=5&table_name=claims");
	}

	/// A capture is an argument of the type its path param is, written into
	/// the path as that type reads it.
	#[beet_core::test]
	fn a_capture_keeps_its_type() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Page {
			/// The page to turn to.
			#[reflect(@ParamOptions::path())]
			page: u32,
			#[reflect(@ParamOptions::path())]
			tags: Vec<String>,
		}
		let declaration = ParamsDeclaration::new::<Page, Page>();
		let pattern = ParamsPattern::from_declarations([(
			Entity::PLACEHOLDER,
			ParamsScope::Route,
			&declaration,
		)])
		.unwrap();
		let inputs = RouteInputs::new(
			&pattern,
			&PathPattern::new("read/:book/:page/*tags").unwrap(),
			"read",
			default(),
		);
		let schema = inputs.schema();
		schema
			.fields
			.iter()
			.map(|field| (field.key.as_str(), field.schema.variant_name()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("book", "String"),
				("page", "U64"),
				("tags", "List"),
			]);
		schema.fields[1]
			.description
			.as_deref()
			.unwrap()
			.xpect_eq("The page to turn to. (one path segment)");
		let request = |value: Value| {
			inputs.request(arguments(value), ArgumentEncoding::Text)
		};
		request(value!({ "book": "a?b", "page": 4, "tags": ["x/y", "z"] }))
			.unwrap()
			.path()
			.xpect_eq(vec!["read", "a?b", "4", "x/y", "z"]);
		for (value, reason) in [
			(value!({ "book": 1, "page": 4, "tags": ["x"] }), "a string"),
			(
				value!({ "book": "a", "page": "x", "tags": ["x"] }),
				"`page` of",
			),
			(
				value!({ "book": "a", "page": 4, "tags": [] }),
				"needs the argument `tags`",
			),
		] {
			request(value)
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}
	}

	#[beet_core::test]
	fn reads_back_the_arguments_a_request_gave() {
		let inputs = inputs(false);
		let request = inputs
			.request(
				arguments(value!({ "rubric": "a", "limit": 5, "dry": true })),
				ArgumentEncoding::Text,
			)
			.unwrap();
		inputs
			.arguments_of(request.parts().params())
			.xpect_eq(arguments(value!({ "dry": true, "limit": 5 })));
	}

	#[beet_core::test]
	fn refuses_a_pinned_or_undeclared_argument() {
		inputs(false)
			.request(
				arguments(value!({ "rubric": "a", "table-name": "x" })),
				ArgumentEncoding::Json,
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("`table-name` is fixed for `eval/grade`");
		inputs(false)
			.request(
				arguments(value!({ "rubric": "a", "bogus": 1 })),
				ArgumentEncoding::Json,
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("`eval/grade` takes no `bogus`");
		// an explicitly untyped route forwards what it does not declare
		inputs(true)
			.request(
				arguments(value!({ "rubric": "a", "bogus": 1 })),
				ArgumentEncoding::Text,
			)
			.unwrap()
			.parts()
			.params()
			.to_query()
			.xpect_eq("bogus:=1&table_name=claims");
	}
}
