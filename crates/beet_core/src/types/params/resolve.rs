//! [`ParamResolver`]: a request's params applied to one value under a
//! [`ParamContract`].
//!
//! The sequence, each step over one working value:
//!
//! 1. **The base**, the value resolution starts from, empty unless given.
//! 2. **The body**, a typed body replacing the whole base, which the
//!    occurrences then override, a list it supplies appended to rather than
//!    started fresh ([`with_body`](ParamResolver::with_body)).
//! 3. **Captures**, each [`PathCapture`] naming a param assigning it, a greedy
//!    one's segments a list's items or the path they were.
//! 4. **The occurrences**, in request order, each its own explicit assignment
//!    and never a deep merge: a whole value replaces its target, a dotted one
//!    sets that field, scalars are last wins, a list's first item on a path the
//!    request has not touched starts a fresh list, and a removal reverts a
//!    field to the default it declares, else makes it absent, refused for a
//!    required field declaring none. An occurrence at, beneath or above a
//!    pinned path is refused.
//! 5. **Defaults**: every absent field, at every depth the value reaches,
//!    that declares a default takes it, an [`OnMissing::Default`] its value
//!    and an [`OnMissing::Zero`] its kind's zero
//!    ([`ValueSchema::fill_declared_in`]).
//! 6. **Pins**, each value the contract pins ([`ParamContract::with_pin`])
//!    written at its path.
//! 7. **Completion**, every required field present.
//!
//! Every occurrence decodes and validates, an overwritten one included, and
//! every problem is collected in occurrence order into one [`ParamError`].
//! Resolution builds a new value, so a consumer sees the complete result or
//! the errors, never a half applied one. A key no param of the contract
//! names is not this contract's and is passed over, a strict url space's
//! refusal being its pattern's.

use super::decode;
use super::decode::Decoded;
use super::decode::Target;
use crate::prelude::*;
use bevy::reflect::TypeInfo;

/// One resolution of a request's params under a [`ParamContract`], see the
/// [module](self) docs.
#[derive(Debug, Clone)]
pub struct ParamResolver<'a> {
	contract: &'a ParamContract,
	base: Map,
	/// Whether the base is a typed body the request supplied, so every list
	/// in it is already touched.
	body: bool,
	captures: Option<&'a PathCaptures>,
	defaults: bool,
	complete: bool,
}

/// What a [`ParamResolver`] resolved: the value, and the paths the request
/// removed that declare no default, so are absent.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamResolution {
	/// The resolved value, a map of the contract's targets.
	pub value: Map,
	/// Each path the request made absent, in its field names.
	pub removed: Vec<Vec<SmolStr>>,
}

impl ParamContract {
	/// A resolution under this contract, filling defaults and completing
	/// required params, see [`ParamResolver`].
	pub fn resolver(&self) -> ParamResolver<'_> {
		ParamResolver {
			contract: self,
			base: Map::default(),
			body: false,
			captures: None,
			defaults: true,
			complete: true,
		}
	}
}

impl<'a> ParamResolver<'a> {
	/// Start from `base` rather than an empty value.
	pub fn with_base(mut self, base: Map) -> Self {
		self.base = base;
		self.body = false;
		self
	}

	/// Start from `body`, a typed body the request supplied whole (step 2):
	/// the occurrences override it in order, and an item on a list it holds
	/// appends, the request having touched the list already.
	pub fn with_body(mut self, body: Map) -> Self {
		self.base = body;
		self.body = true;
		self
	}

	/// Apply `captures` before the occurrences, refusing an occurrence on a
	/// captured param.
	pub fn with_captures(mut self, captures: &'a PathCaptures) -> Self {
		self.captures = Some(captures);
		self
	}

	/// Whether to fill defaults (step 5), by default true.
	pub fn with_defaults(mut self, defaults: bool) -> Self {
		self.defaults = defaults;
		self
	}

	/// Whether to require every required param (step 7), by default true:
	/// false only checks what the request supplied, so answering middleware
	/// like `--help` runs without every required param.
	pub fn with_complete(mut self, complete: bool) -> Self {
		self.complete = complete;
		self
	}

	/// Resolve `params`, see the [module](self) docs.
	///
	/// ## Errors
	///
	/// Errors with every problem found, in occurrence order.
	pub fn resolve(
		self,
		params: &RequestParams,
	) -> Result<ParamResolution, ParamError> {
		let mut walk = Walk {
			contract: self.contract,
			value: self.base,
			// a body is a whole value at the root, touching every list
			touched: match self.body {
				true => vec![Vec::new()],
				false => Vec::new(),
			},
			removed: Vec::new(),
			captured: Vec::new(),
			failed: Vec::new(),
			issues: Vec::new(),
		};
		if let Some(captures) = self.captures {
			for capture in captures.iter() {
				walk.capture(capture);
			}
		}
		for (index, entry) in params.iter().enumerate() {
			let issues = walk.issues.len();
			walk.occurrence(index + 1, entry);
			if walk.issues.len() > issues
				&& let Some(field) = self
					.contract
					.find(entry.key.split('.').next().unwrap_or_default())
			{
				walk.failed.push(field.key().into());
			}
		}
		if self.defaults {
			for field in self.contract.fields() {
				walk.fill(field);
			}
		}
		for pin in self.contract.pins() {
			walk.pin(pin);
		}
		if self.complete {
			for field in self.contract.fields() {
				walk.complete_root(field);
			}
		}
		match ParamError::from_issues(walk.issues) {
			Some(err) => Err(err),
			None => ParamResolution {
				value: walk.value,
				removed: walk.removed,
			}
			.xok(),
		}
	}
}

/// The working state of one resolution.
struct Walk<'a> {
	contract: &'a ParamContract,
	/// The working value.
	value: Map,
	/// Each path a whole value or removal was assigned at during this
	/// request: a list at or beneath one appends rather than starting fresh.
	touched: Vec<Vec<SmolStr>>,
	/// Each path removed, never refilled by a default.
	removed: Vec<Vec<SmolStr>>,
	/// The params a capture assigned.
	captured: Vec<SmolStr>,
	/// The params an occurrence failed for, never also reported missing.
	failed: Vec<SmolStr>,
	issues: Vec<ParamIssue>,
}

/// Where an occurrence lands: its target, the value path, and whether the
/// field there is required and declares a default.
struct Landing<'a> {
	target: Target<'a>,
	path: Vec<SmolStr>,
	required: bool,
	defaulted: bool,
}

impl<'a> Walk<'a> {
	/// Step 3: one capture, its segments a list's items or the path they
	/// were.
	fn capture(&mut self, capture: &PathCapture) {
		let Some(field) = self.contract.find(&capture.name) else {
			return;
		};
		self.captured.push(field.key().into());
		let flag = field.flag();
		let target = Target {
			schema: field.schema(),
			info: self.leaf(field.leaf(), field.schema()),
			path: &flag,
		};
		let decoded = match target.unwrap().schema {
			ValueSchema::List(_) => capture
				.segments
				.iter()
				.map(|segment| {
					decode::decode(&ParamInput::Text(segment.clone()), target)
				})
				.map(|decoded| match decoded? {
					Decoded::Item(value) | Decoded::Whole(value) => Ok(value),
					Decoded::Remove => unreachable!("text never removes"),
				})
				.collect::<Result<Vec<_>, _>>()
				.map(|items| Decoded::Whole(Value::List(items))),
			_ => decode::decode(
				&ParamInput::Text(capture.segments.join("/").into()),
				target,
			),
		};
		match decoded {
			Ok(decoded) => self.assign(field.target().to_vec(), decoded, false),
			Err(problem) => {
				self.issues.push(ParamIssue::of_field(field, problem))
			}
		}
	}

	/// Step 4: one occurrence, at its 1-based `position`.
	fn occurrence(&mut self, position: usize, entry: &ParamEntry) {
		if let Some(pin) = self.contract.pinned(&entry.key) {
			return self.refuse_pinned(position, entry, pin);
		}
		let (root_key, rest) = match entry.key.split_once('.') {
			Some((root_key, rest)) => (root_key, Some(rest)),
			None => (entry.key.as_str(), None),
		};
		let Some(field) = self.contract.find(root_key) else {
			return;
		};
		let mut flag_path = field.flag().to_string();
		let landing = match Self::names(field, rest).and_then(|rest| {
			let rest = rest.iter().map(SmolStr::as_str).collect::<Vec<_>>();
			self.land(field, &rest, &mut flag_path)
		}) {
			Ok(landing) => landing,
			Err(reason) => {
				return self.issues.push(
					ParamIssue::new(&flag_path, ParamProblem::Invalid {
						reason,
					})
					.with_occurrence(position, entry.to_cli_token()),
				);
			}
		};
		let written = match landing.target.unwrap().schema {
			ValueSchema::String(schema) if schema.sensitive => ParamEntry::new(
				entry.key.clone(),
				ParamInput::Text("***".into()),
			)
			.to_cli_token(),
			_ => entry.to_cli_token(),
		};
		let issue = |problem| {
			ParamIssue::new(&flag_path, problem)
				.with_occurrence(position, written.clone())
		};
		let invalid = |reason: String| issue(ParamProblem::Invalid { reason });
		if self.captured.iter().any(|key| key == field.key()) {
			return self.issues.push(invalid(format!(
				"`{}` is captured from the path, so the request cannot also set it",
				field.flag()
			)));
		}
		let target = Target {
			path: &flag_path,
			..landing.target
		};
		let decoded = match decode::decode(&entry.input, target) {
			Ok(decoded) => decoded,
			Err(problem) => return self.issues.push(issue(problem)),
		};
		if decoded == Decoded::Remove && landing.required && !landing.defaulted
		{
			return self.issues.push(invalid(format!(
				"cannot remove `{flag_path}`, it is required"
			)));
		}
		if let Err(reason) = Self::validate(&decoded, target) {
			return self.issues.push(invalid(reason));
		}
		if let Err(reason) = self.prepare_parents(&landing.path, &flag_path) {
			return self.issues.push(invalid(reason));
		}
		self.assign(landing.path, decoded, landing.defaulted);
	}

	/// Refuse the occurrence at `position`, which reaches `pin`: at or
	/// beneath it, setting what the contract fixes, or above it, a whole value
	/// that would overwrite it.
	fn refuse_pinned(
		&mut self,
		position: usize,
		entry: &ParamEntry,
		pin: &ParamPin,
	) {
		let written = field_name_ext::flag_path(entry.key.split('.'));
		let pinned =
			field_name_ext::flag_path(pin.path.iter().map(SmolStr::as_str));
		let reason = match entry.key.split('.').count() < pin.path.len() {
			true => format!(
				"`--{written}` would overwrite `--{pinned}`, which is pinned, so the request cannot set it whole"
			),
			false => {
				format!("`--{pinned}` is pinned, so the request cannot set it")
			}
		};
		self.issues.push(
			ParamIssue::new(&written, ParamProblem::Invalid { reason })
				.with_occurrence(position, entry.to_cli_token()),
		);
	}

	/// The field names of a request path after its param, read by a
	/// [`SceneAddress`]'s field production and refusing an index, which a
	/// request path never takes: `rows.[0]` is refused, `rows.0` a key.
	fn names(
		field: &ParamField,
		rest: Option<&str>,
	) -> Result<Vec<SmolStr>, String> {
		let Some(rest) = rest else {
			return Ok(Vec::new());
		};
		let path = SceneAddress::parse(rest, AddressRoot::Value)
			.map_err(|err| err.to_string())?
			.field()
			.clone();
		path.into_inner()
			.into_iter()
			.map(|segment| match segment {
				FieldSegment::ObjectKey(name) => Ok(name),
				FieldSegment::ArrayIndex(index) => Err(format!(
					"`{}.{rest}` indexes `[{index}]`, and a request path \
					 names fields alone",
					field.flag()
				)),
			})
			.collect()
	}

	/// Descend from `field` through the dotted `rest`, a segment matching a
	/// struct's field by its name or flag spelling and a map's key exactly,
	/// extending `flag_path` as it goes.
	fn land(
		&self,
		field: &'a ParamField,
		rest: &[&str],
		flag_path: &mut String,
	) -> Result<Landing<'a>, String> {
		let mut schema = field.schema();
		let mut info = self.leaf(field.leaf(), schema);
		let mut required = field.field().required;
		let mut defaulted = Self::declares_default(&field.field().on_missing);
		let mut path = field.target().to_vec();
		for segment in rest {
			let unwrapped = Target {
				schema,
				info,
				path: "",
			}
			.unwrap();
			match unwrapped.schema {
				ValueSchema::Struct(schema_struct) => {
					let Some(next) = schema_struct.fields.iter().find(|next| {
						field_name_ext::same_key(&next.key, segment)
					}) else {
						let near = str_ext::closest(
							segment,
							schema_struct
								.fields
								.iter()
								.map(|next| next.key.as_str()),
						);
						return Err(match near {
							Some(near) => format!(
								"`{flag_path}` has no field `{segment}`, did you mean `{}`?",
								field_name_ext::flag(near)
							),
							None => {
								format!(
									"`{flag_path}` has no field `{segment}`"
								)
							}
						});
					};
					schema = &next.schema;
					info = self.leaf(
						decode::struct_field_info(unwrapped.info, &next.key),
						schema,
					);
					required = next.required;
					defaulted = Self::declares_default(&next.on_missing);
					path.push(next.key.clone());
					flag_path.push('.');
					flag_path.push_str(&field_name_ext::flag(&next.key));
				}
				ValueSchema::Map(map) => {
					schema = match map {
						MapSchema::Uniform { value } => value,
						MapSchema::Keyed => &ValueSchema::Any,
					};
					info = self.leaf(
						unwrapped.info.and_then(|info| match info {
							TypeInfo::Map(map) => map.value_info(),
							_ => None,
						}),
						schema,
					);
					required = false;
					defaulted = false;
					path.push((*segment).into());
					flag_path.push('.');
					flag_path.push_str(segment);
				}
				other => {
					return Err(format!(
						"`{flag_path}` is {} and has no field `{segment}`",
						Self::kind_phrase(other)
					));
				}
			}
		}
		Landing {
			target: Target {
				schema,
				info,
				path: "",
			},
			path,
			required,
			defaulted,
		}
		.xok()
	}

	/// The reflected type at a path: the one reflected there, else the
	/// one the named `schema` stands for ([`ParamContract::named_type`]).
	fn leaf(
		&self,
		reflected: Option<&'static TypeInfo>,
		schema: &ValueSchema,
	) -> Option<&'static TypeInfo> {
		reflected.or_else(|| self.contract.named_type(schema))
	}

	/// A schema's kind as a sentence names it, ie `a number`.
	fn kind_phrase(schema: &ValueSchema) -> &'static str {
		match schema {
			ValueSchema::Bool(_) => "a bool",
			ValueSchema::I64(_) | ValueSchema::U64(_) | ValueSchema::F64(_) => {
				"a number"
			}
			ValueSchema::String(_) => "a string",
			ValueSchema::Bytes(_) => "bytes",
			ValueSchema::List(_) => "a list",
			ValueSchema::Tuple(_) => "a tuple",
			ValueSchema::Enum(_) => "an enum",
			ValueSchema::Entity(_) => "an entity",
			ValueSchema::Null => "null",
			ValueSchema::Any
			| ValueSchema::Ref(_)
			| ValueSchema::Optional(_) => "any value",
			ValueSchema::Struct(_) | ValueSchema::Map(_) => "an object",
		}
	}

	/// Check a decoded value against the constraints of the schema it lands
	/// in, ie a string's maximum length, a whole value first completed by
	/// the defaults step 5 would give it.
	fn validate(decoded: &Decoded, target: Target) -> Result<(), String> {
		let (mut value, schema) = match decoded {
			Decoded::Whole(value) => (value.clone(), target.schema),
			Decoded::Item(value) => match target.unwrap().schema {
				ValueSchema::List(list) => (value.clone(), list.item.as_ref()),
				_ => return Ok(()),
			},
			Decoded::Remove => return Ok(()),
		};
		schema.fill_declared_in(
			SchemaResolver::default(),
			&mut value,
			&mut Vec::new(),
		);
		let errors = async_ext::try_block_on(schema.validate(&mut value))
			.map_err(|err| err.to_string())?;
		match errors.as_slice() {
			[] => Ok(()),
			errors => Err(errors
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join(", ")),
		}
	}

	/// Make the parents of `path` assignable: an absent one created as an
	/// empty object, a null one refused, since null is a deliberate value.
	fn prepare_parents(
		&mut self,
		path: &[SmolStr],
		flag_path: &str,
	) -> Result<(), String> {
		let mut current = &mut self.value;
		for (depth, segment) in
			path[..path.len().saturating_sub(1)].iter().enumerate()
		{
			let parent = || {
				field_name_ext::flag_path(
					path[..=depth].iter().map(SmolStr::as_str),
				)
			};
			let entry =
				current.0.entry(segment.clone()).or_insert_with(Value::map);
			current = match entry {
				Value::Map(map) => map,
				Value::Null => {
					return Err(format!(
						"`{}` is null, set it whole first, ie `--{}={{..}}`",
						parent(),
						parent()
					));
				}
				other => {
					return Err(format!(
						"`{flag_path}` cannot be set, `{}` holds {} rather than an object",
						parent(),
						other.kind()
					));
				}
			};
		}
		Ok(())
	}

	/// Whether a field with `on_missing` declares the default a removal
	/// reverts it to.
	fn declares_default(on_missing: &Option<OnMissing>) -> bool {
		matches!(on_missing, Some(OnMissing::Default(_) | OnMissing::Zero))
	}

	/// Assign `decoded` at `path`, its parents already prepared, a removal
	/// of a field declaring a default (`defaulted`) left for step 5 to
	/// revert.
	fn assign(
		&mut self,
		path: Vec<SmolStr>,
		decoded: Decoded,
		defaulted: bool,
	) {
		self.removed.retain(|removed| !path.starts_with(removed));
		let Some((last, parents)) = path.split_last() else {
			return;
		};
		let fresh =
			!self.touched.iter().any(|touched| path.starts_with(touched));
		let Some(parent) = Self::map_at(&mut self.value, parents) else {
			return;
		};
		match decoded {
			Decoded::Whole(value) => {
				parent.insert(last.clone(), value);
				self.touched.push(path);
			}
			Decoded::Item(value) => {
				match parent.0.get_mut(last.as_str()) {
					Some(Value::List(items)) if !fresh => items.push(value),
					_ => {
						parent.insert(last.clone(), Value::List(vec![value]));
					}
				}
				if fresh {
					self.touched.push(path);
				}
			}
			Decoded::Remove => {
				parent.remove(last);
				if !defaulted {
					self.removed.push(path.clone());
				}
				self.touched.push(path);
			}
		}
	}

	/// The map at `path`, creating absent ones.
	fn map_at<'m>(map: &'m mut Map, path: &[SmolStr]) -> Option<&'m mut Map> {
		let mut current = map;
		for segment in path {
			current = match current
				.0
				.entry(segment.clone())
				.or_insert_with(Value::map)
			{
				Value::Map(map) => map,
				_ => return None,
			};
		}
		Some(current)
	}

	/// The value at `path`, if any.
	fn get(&self, path: &[SmolStr]) -> Option<&Value> {
		let (first, rest) = path.split_first()?;
		let mut current = self.value.0.get(first.as_str())?;
		for segment in rest {
			current = current.get(segment)?;
		}
		Some(current)
	}

	/// Step 5 for a root param: its default where it is absent and declares
	/// one, then every absent field beneath it declaring one.
	fn fill(&mut self, field: &ParamField) {
		let path = field.target();
		if self.get(path).is_none() {
			let default = match &field.field().on_missing {
				Some(OnMissing::Default(value)) => value.clone(),
				Some(OnMissing::Zero) => {
					field.schema().fill_zero_in(SchemaResolver::default())
				}
				_ => return,
			};
			let Some((last, parents)) = path.split_last() else {
				return;
			};
			let Some(parent) = Self::map_at(&mut self.value, parents) else {
				return;
			};
			parent.insert(last.clone(), default);
		}
		if let Some(value) = self.get_mut(path) {
			field.schema().fill_declared_in(
				SchemaResolver::default(),
				value,
				&mut Vec::new(),
			);
		}
	}

	/// The value at `path`, mutably.
	fn get_mut(&mut self, path: &[SmolStr]) -> Option<&mut Value> {
		let (first, rest) = path.split_first()?;
		let mut current = self.value.0.get_mut(first.as_str())?;
		for segment in rest {
			current = current.get_mut(segment)?;
		}
		Some(current)
	}

	/// Step 6: write `pin`'s value at its path.
	fn pin(&mut self, pin: &ParamPin) {
		let Some((last, parents)) = pin.path.split_last() else {
			return;
		};
		if let Some(parent) = Self::map_at(&mut self.value, parents) {
			parent.insert(last.clone(), pin.value.clone());
		}
	}

	/// Step 7 for a root param.
	fn complete_root(&mut self, field: &ParamField) {
		let flag = field.flag();
		if self.failed.iter().any(|key| key == field.key()) {
			return;
		}
		match self.get(field.target()).cloned() {
			None if field.field().required => {
				self.issues
					.push(ParamIssue::of_field(field, ParamProblem::Missing));
			}
			None => {}
			Some(value) => self.complete_value(&value, field.schema(), &flag),
		}
	}

	/// Step 7 within a present value, every required struct field present.
	fn complete_value(
		&mut self,
		value: &Value,
		schema: &ValueSchema,
		field_path: &str,
	) {
		match (schema, value) {
			(ValueSchema::Optional(inner), value) => {
				self.complete_value(value, inner, field_path)
			}
			(ValueSchema::Struct(schema), Value::Map(map)) => {
				for field in &schema.fields {
					let path = format!(
						"{field_path}.{}",
						field_name_ext::flag(&field.key)
					);
					match map.0.get(field.key.as_str()) {
						None if field.required => self.issues.push(
							ParamIssue::new(&path, ParamProblem::Missing),
						),
						None => {}
						Some(child) => {
							self.complete_value(child, &field.schema, &path)
						}
					}
				}
			}
			(ValueSchema::List(list), Value::List(items)) => {
				for item in items {
					self.complete_value(item, &list.item, field_path);
				}
			}
			_ => {}
		}
	}
}
