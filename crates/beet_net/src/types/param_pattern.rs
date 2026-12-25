use super::*;
use beet_core::prelude::*;

/// The params one route takes: the union over every extractor that runs for
/// it, each param beside every extractor declaring it, so `--help`, the strict
/// refusal and the `400` explanation all read the one pattern.
///
/// A path param is one of them, held apart from the flags: it is a segment of
/// the route's path, so no request spells it `--name`.
///
/// Collected per route by the router from the [`RouteParams`] on the route
/// and its steps and the [`SubtreeParams`] on the route and every ancestor.
/// Two extractors naming one key must declare the same param, see
/// [`from_declarations`](Self::from_declarations).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParamsPattern {
	/// Each flag once, sorted by key.
	flags: Vec<PatternParam>,
	/// Each path param once, in declaration order.
	path_params: Vec<PatternParam>,
	/// Every extractor, in the order the collector supplied them.
	extractors: Vec<ParamsExtractor>,
	/// Every extractor's declaration, which [`validate`](Self::validate)
	/// reads a request by.
	declarations: Vec<ParamsDeclaration>,
	/// Whether any extractor takes any param, see [`AnyParams`].
	takes_any: bool,
}

/// What [`ParamsPattern::validate`] holds a request's params to, each level
/// adding to the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamsValidation {
	/// Every occurrence decodes and its path exists in the param it names:
	/// what any routed request is refused for before its route runs, since
	/// the extractor's read would refuse it anyway.
	Readable,
	/// And no root key the pattern does not declare: a strict url space's
	/// refusal, see [`RejectUnknownParams`].
	Strict,
	/// And every required param present: params stored to be sent later, ie
	/// the check an eval names, which no middleware answers before its route
	/// runs as `--help` answers a request leaving a required param out.
	Complete,
}

/// One param of a [`ParamsPattern`], beside every extractor declaring it.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternParam {
	/// The param, as its first extractor declared it.
	pub meta: ParamField,
	/// Every extractor declaring it.
	pub extractors: Vec<ParamsExtractor>,
}

/// One extractor a [`ParamsPattern`]'s params come from: its declaration on
/// one entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamsExtractor {
	/// The entity the extractor sits on.
	pub entity: Entity,
	/// The extractor's short type name, ie `CliServer`.
	pub name: SmolStr,
	/// Which list the declaration came from.
	pub scope: ParamsScope,
}

impl ParamsPattern {
	/// The CLI's request body, lifted out of the params by
	/// [`Request::from_cli_args`] when given once.
	pub const BODY: &'static str = "body";

	/// The pattern of `declarations`, each the entity it sits on, its scope
	/// and what it declares.
	///
	/// ## Errors
	///
	/// Errors when two extractors name one key with different schemas or
	/// types. One param declared twice is two extractors of the same param,
	/// kept once with both extractors.
	pub fn from_declarations<'a>(
		declarations: impl IntoIterator<
			Item = (Entity, ParamsScope, &'a ParamsDeclaration),
		>,
	) -> Result<Self> {
		let mut pattern = Self::default();
		for (entity, scope, declaration) in declarations {
			let extractor = ParamsExtractor {
				entity,
				name: declaration.name().clone(),
				scope,
			};
			pattern.takes_any |= declaration.takes_any();
			for field in declaration.fields() {
				pattern.add(&extractor, field)?;
			}
			pattern.declarations.push(declaration.clone());
			if !pattern.extractors.contains(&extractor) {
				pattern.extractors.push(extractor);
			}
		}
		pattern
			.flags
			.sort_by(|left, right| left.meta.key().cmp(right.meta.key()));
		pattern.xok()
	}

	/// Add `field` declared by `extractor`, applying the conflict rule.
	fn add(
		&mut self,
		extractor: &ParamsExtractor,
		field: &ParamField,
	) -> Result {
		let list = match field.path() {
			Some(_) => &mut self.path_params,
			None => &mut self.flags,
		};
		let Some(item) =
			list.iter_mut().find(|item| item.meta.key() == field.key())
		else {
			list.push(PatternParam {
				meta: field.clone(),
				extractors: vec![extractor.clone()],
			});
			return Ok(());
		};
		if !item.meta.same_declaration(field) {
			bevybail!(
				"conflicting declarations of {}: `{}` takes {}, `{}` takes {}",
				item.meta.spelling(),
				item.extractors[0].name,
				item.meta.kind(),
				extractor.name,
				field.kind(),
			);
		}
		if !item.extractors.contains(extractor) {
			item.extractors.push(extractor.clone());
		}
		Ok(())
	}

	/// Each flag once, sorted by key, beside its extractors.
	pub fn flags(&self) -> &[PatternParam] { &self.flags }

	/// Each path param once, in declaration order, beside its extractors.
	pub fn path_params(&self) -> &[PatternParam] { &self.path_params }

	/// The path param capturing the segment `name` names.
	pub fn path_param(&self, name: &str) -> Option<&ParamField> {
		self.path_params
			.iter()
			.map(|item| &item.meta)
			.find(|field| field.matches(name))
	}

	/// Each declared flag once, sorted by key.
	pub fn flag_fields(&self) -> impl Iterator<Item = &ParamField> {
		self.flags.iter().map(|item| &item.meta)
	}

	/// Whether any extractor takes any param, so no param is unknown, see
	/// [`AnyParams`].
	pub fn takes_any(&self) -> bool { self.takes_any }

	/// The flags the route itself takes, its own extractors' and its steps'
	/// ([`ParamsScope::Route`]), sorted by key.
	pub fn own_flags(&self) -> impl Iterator<Item = &ParamField> {
		self.flags
			.iter()
			.filter(|item| {
				item.extractors
					.iter()
					.any(|extractor| extractor.scope == ParamsScope::Route)
			})
			.map(|item| &item.meta)
	}

	/// Each subtree extractor ([`ParamsScope::Subtree`]) in collector order,
	/// beside the flags it takes, sorted by key.
	pub fn inherited(
		&self,
	) -> impl Iterator<Item = (&ParamsExtractor, Vec<&ParamField>)> {
		self.extractors
			.iter()
			.filter(|extractor| extractor.scope == ParamsScope::Subtree)
			.map(|extractor| {
				let params = self
					.flags
					.iter()
					.filter(|item| item.extractors.contains(extractor))
					.map(|item| &item.meta)
					.collect();
				(extractor, params)
			})
	}

	/// The declared flag the request `key` names at its root, ie `stem` for
	/// `stem.height`: by its name, flag spelling or short alias.
	pub fn flag(&self, key: &str) -> Option<&ParamField> {
		let root = key.split('.').next().unwrap_or_default();
		self.flag_fields().find(|field| field.matches(root))
	}

	/// Whether the request `key` names a declared flag at its root, or
	/// reaches a pinned value, which its declaration refuses by name rather
	/// than as unknown.
	pub fn declares_flag(&self, key: &str) -> bool {
		self.flag(key).is_some()
			|| self
				.declarations
				.iter()
				.any(|declaration| declaration.pins(key))
	}

	/// Refuses, as a `400` [`HttpError`] carrying the
	/// [`refusal`](Self::refusal) message, params this pattern does not take
	/// under `validation`: the read of a request without running its route,
	/// which the router makes after matching and before the route runs.
	pub fn validate(
		&self,
		parts: &RequestParts,
		validation: ParamsValidation,
	) -> Result {
		match self.refusal(parts, validation) {
			Some(message) => Err(HttpError::bad_request(message).into()),
			None => Ok(()),
		}
	}

	/// The message refusing the params `parts` carry under `validation`,
	/// `None` when the pattern takes them: a second request body, a path
	/// param spelled as a flag, which no url space takes, from
	/// [`ParamsValidation::Strict`] the [`unknown`](Self::unknown) message,
	/// then every problem a declaration's resolution finds, its captures
	/// included and under [`ParamsValidation::Complete`] a required param
	/// absent, each [`explain`](Self::explain)ed as `--help` lists it.
	pub fn refusal(
		&self,
		parts: &RequestParts,
		validation: ParamsValidation,
	) -> Option<String> {
		let params = parts.params();
		let bodies = params.inputs(Self::BODY).count();
		if bodies > 0 {
			return Some(format!(
				"`--{}` is the request body, given once, not {bodies} times",
				Self::BODY
			));
		}
		if let Some(positional) = self.positional(params) {
			return Some(positional);
		}
		if validation != ParamsValidation::Readable
			&& let Some(unknown) = self.unknown(params)
		{
			return Some(unknown);
		}
		let complete = validation == ParamsValidation::Complete;
		let messages = self
			.declarations
			.iter()
			.filter_map(|declaration| {
				declaration
					.validate(params, parts.captures(), complete)
					.err()
			})
			.map(|err| self.explain(&err))
			.collect::<Vec<_>>();
		(!messages.is_empty()).then(|| messages.join("\n"))
	}

	/// The message naming every path param `params` spells as a flag, `None`
	/// when it spells none.
	fn positional(&self, params: &RequestParams) -> Option<String> {
		let messages = params
			.keys()
			.into_iter()
			.filter_map(|key| {
				let field = self.path_param(key.split('.').next()?)?;
				format!(
					"`--{key}` is positional, the {} of the route's path\n{}",
					field.spelling(),
					field.summary()
				)
				.xsome()
			})
			.collect::<Vec<_>>();
		(!messages.is_empty()).then(|| messages.join("\n"))
	}

	/// The message naming every param `params` carries that nothing declares,
	/// in occurrence order, each with the declared one it most plausibly
	/// misspells, so `--elevate` reads `did you mean --elevated?`. `None` when
	/// every param is declared, as is any param to a pattern taking any.
	pub fn unknown(&self, params: &RequestParams) -> Option<String> {
		if self.takes_any {
			return None;
		}
		let unknown = params
			.keys()
			.into_iter()
			.filter(|key| !self.declares_flag(key))
			.map(|key| self.describe_unknown(key))
			.collect::<Vec<_>>();
		match unknown.as_slice() {
			[] => None,
			[one] => Some(format!("unknown param {one}")),
			many => Some(format!(
				"unknown params:\n{}",
				many.iter()
					.map(|line| format!("- {line}"))
					.collect::<Vec<_>>()
					.join("\n")
			)),
		}
	}

	/// The message for params the request got wrong: each [`ParamIssue`],
	/// then the param as `--help` lists it, its kind and doc line, where
	/// something here declares it.
	pub fn explain(&self, err: &ParamError) -> String {
		err.issues()
			.iter()
			.map(|issue| {
				match self
					.path_param(issue.root())
					.or_else(|| self.flag(issue.root()))
				{
					Some(field) => format!("{issue}\n{}", field.summary()),
					None => issue.to_string(),
				}
			})
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// `params` less every one nothing declares, in order: what a command
	/// line rebuilt from a request may repeat, since a typo the request
	/// carried is no instruction to pass on. A pattern taking any keeps them
	/// all.
	pub fn recognised(&self, params: &RequestParams) -> RequestParams {
		let mut params = params.clone();
		params.retain(|entry| self.takes_any || self.declares_flag(&entry.key));
		params
	}

	/// One unknown param as the error names it, spelled as typed (`-x` for a
	/// short flag), with the closest declared one.
	fn describe_unknown(&self, key: &str) -> String {
		let dashes = match key.chars().count() {
			1 => "-",
			_ => "--",
		};
		let flags =
			self.flag_fields().map(ParamField::flag).collect::<Vec<_>>();
		match str_ext::closest(
			&field_name_ext::flag(&key.replace('_', "-")),
			flags.iter().map(SmolStr::as_str),
		) {
			Some(near) => format!("`{dashes}{key}`, did you mean `--{near}`?"),
			None => format!("`{dashes}{key}`"),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::reflect::Typed;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct PatternDeployParams {
		elevated: bool,
		dry_run: bool,
	}

	/// The pattern of `declarations`, each read by a route on a placeholder.
	fn pattern(declarations: &[ParamsDeclaration]) -> Result<ParamsPattern> {
		ParamsPattern::from_declarations(declarations.iter().map(
			|declaration| {
				(Entity::PLACEHOLDER, ParamsScope::Route, declaration)
			},
		))
	}

	fn deploy() -> ParamsPattern {
		pattern(&[ParamsDeclaration::new::<
			PatternDeployParams,
			PatternDeployParams,
		>()])
		.unwrap()
	}

	fn parts(args: &str) -> RequestParts {
		Request::from_cli_str(args).request_parts().clone()
	}

	#[beet_core::test]
	fn accepts_declared_keys_in_either_spelling() {
		deploy()
			.validate(
				&parts("--elevated --dry-run --dry_run"),
				ParamsValidation::Strict,
			)
			.unwrap();
	}

	/// The unknown are named in occurrence order, each with its closest
	/// declared param.
	#[beet_core::test]
	fn suggests_the_closest_declared_param() {
		deploy()
			.unknown(parts("--elevate").params())
			.unwrap()
			.xpect_eq("unknown param `--elevate`, did you mean `--elevated`?");
		deploy()
			.unknown(parts("--elevate --color").params())
			.unwrap()
			.xpect_eq(
				"unknown params:\n- `--elevate`, did you mean `--elevated`?\n- `--color`",
			);
	}

	/// The refusal is a `400`, so a CLI exits with its usage-error code and a
	/// response carries the message alone.
	#[beet_core::test]
	fn rejects_as_a_bad_request() {
		let response = Response::from(
			deploy()
				.validate(&parts("--elevate"), ParamsValidation::Strict)
				.unwrap_err(),
		);
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A param the request got wrong is named with its kind and doc line, as
	/// `--help` lists it.
	#[beet_core::test]
	fn explains_a_param_error_by_its_declaration() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct DeclaredServeParams {
			#[reflect(@ParamOptions::desc("The port to listen on."))]
			port: u16,
		}
		let pattern = pattern(&[ParamsDeclaration::new::<
			DeclaredServeParams,
			DeclaredServeParams,
		>()])
		.unwrap();
		pattern.explain(&ParamError::missing("port")).xpect_eq(
			"missing required param `--port`\n`--port` (u16): The port to listen on.",
		);
		// an undeclared key has no declaration to read
		pattern
			.explain(&ParamError::missing("host"))
			.xpect_eq("missing required param `--host`");
	}

	/// A pattern taking any param knows none as unknown, and keeps every one
	/// it recognises.
	#[beet_core::test]
	fn any_params_refuses_nothing() {
		let pattern = pattern(&[ParamsDeclaration::new::<
			PatternDeployParams,
			(PatternDeployParams, AnyParams),
		>()])
		.unwrap();
		pattern.takes_any().xpect_true();
		pattern
			.validate(&parts("--nocapture"), ParamsValidation::Complete)
			.unwrap();
		pattern
			.recognised(parts("--nocapture").params())
			.contains("nocapture")
			.xpect_true();
	}

	/// Each level refuses what the one before does and more: a value no
	/// declaration reads, an undeclared key, a required param absent, each in
	/// the message the router's `400` carries.
	#[beet_core::test]
	fn validates_by_level() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct LeveledServeParams {
			#[reflect(@ParamOptions::desc("The port to listen on."))]
			port: u16,
			verbose: bool,
		}
		let pattern = pattern(&[ParamsDeclaration::new::<
			LeveledServeParams,
			LeveledServeParams,
		>()])
		.unwrap();
		let refusal =
			|args: &str, validation| pattern.refusal(&parts(args), validation);
		use ParamsValidation::*;
		refusal("--port=abc", Readable)
			.unwrap()
			.xpect_starts_with(
				"invalid param `--port` (occurrence 1, `--port=abc`)",
			)
			.xpect_contains("\n`--port` (u16): The port to listen on.");
		refusal("--verbose --color", Readable).xpect_none();
		refusal("--verbose --color", Strict)
			.unwrap()
			.xpect_eq("unknown param `--color`");
		refusal("--verbose", Strict).xpect_none();
		refusal("--verbose", Complete)
			.unwrap()
			.xpect_starts_with("missing required param `--port`");
		refusal("--port=80", Complete).xpect_none();
		// a supplied value validates whatever the level, an overwritten one
		// included
		refusal("--port=abc --port=80", Readable)
			.unwrap()
			.xpect_contains("occurrence 1");
	}

	/// A declaration built from data reads by its fields' schemas.
	#[beet_core::test]
	fn validates_a_data_declaration_by_its_fields() {
		let pattern = pattern(&[ParamsDeclaration::named(
			"Group",
			[
				ParamField::of_type::<bool>("force").unwrap(),
				ParamField::of_type::<String>("name").unwrap(),
			],
			false,
		)])
		.unwrap();
		let refusal =
			|args: &str, validation| pattern.refusal(&parts(args), validation);
		refusal("--name", ParamsValidation::Readable)
			.unwrap()
			.xpect_starts_with(
				"`--name` (occurrence 1, `--name`) needs a value",
			);
		refusal("--name=a --name=b", ParamsValidation::Readable).xpect_none();
		refusal("--force", ParamsValidation::Complete)
			.unwrap()
			.xpect_starts_with("missing required param `--name`");
	}

	/// A strict check and the read agree on a key's spellings, so neither
	/// refuses what the other reads.
	#[beet_core::test]
	fn strict_check_and_read_agree_on_spellings() {
		#[derive(Debug, PartialEq, Reflect)]
		struct Stroke {
			stroke_width: u32,
		}
		let pattern =
			pattern(&[ParamsDeclaration::new::<Stroke, Stroke>()]).unwrap();
		for args in ["--stroke-width=2", "--stroke_width=2"] {
			pattern
				.validate(&parts(args), ParamsValidation::Strict)
				.unwrap();
			parts(args)
				.parse_params::<Stroke>()
				.unwrap()
				.xpect_eq(Stroke { stroke_width: 2 });
		}
		// a spelling the read cannot match is unknown to both
		pattern
			.validate(&parts("--strokeWidth=2"), ParamsValidation::Strict)
			.unwrap_err();
	}

	/// A short alias is declared, so a strict check accepts it and the read
	/// reads it.
	#[beet_core::test]
	fn short_aliases_are_read() {
		#[derive(Debug, PartialEq, Reflect)]
		struct Fix {
			#[reflect(@ParamOptions::short('f'))]
			fix: bool,
		}
		let pattern = pattern(&[ParamsDeclaration::new::<Fix, Fix>()]).unwrap();
		pattern
			.validate(&parts("-f"), ParamsValidation::Strict)
			.unwrap();
		parts("-f").parse_params::<Fix>().unwrap().fix.xpect_true();
	}

	/// A request carries one body.
	#[beet_core::test]
	fn refuses_a_second_body() {
		deploy()
			.refusal(&parts("--body=1 --body=2"), ParamsValidation::Readable)
			.unwrap()
			.xpect_contains("given once, not 2 times");
	}

	#[beet_core::test]
	fn recognised_drops_the_unknown() {
		let recognised =
			deploy().recognised(parts("--elevate --dry-run").params());
		recognised.contains("dry-run").xpect_true();
		recognised.contains("elevate").xpect_false();
	}

	/// One key of two types is a contradiction, even two opaque types alike
	/// in schema; one key of one type is two extractors of the same param,
	/// kept once beside both.
	#[beet_core::test]
	fn conflicts_on_declaration_not_on_sources() {
		fn port<T: Typed>(name: &str) -> ParamsDeclaration {
			ParamsDeclaration::named(
				name,
				[ParamField::of_type::<T>("port").unwrap()],
				false,
			)
		}
		#[derive(Reflect)]
		#[reflect(opaque)]
		#[derive(Clone)]
		struct NetPort;
		#[derive(Reflect)]
		#[reflect(opaque)]
		#[derive(Clone)]
		struct TuiPort;
		pattern(&[port::<u16>("HttpServer"), port::<String>("Serve")])
			.unwrap_err()
			.to_string()
			.xpect_contains("conflicting declarations of `--port`");
		pattern(&[port::<NetPort>("HttpServer"), port::<TuiPort>("Serve")])
			.unwrap_err()
			.to_string()
			.xpect_contains("conflicting declarations of `--port`");
		let pattern =
			pattern(&[port::<u16>("HttpServer"), port::<u16>("TuiServer")])
				.unwrap();
		pattern.flags().len().xpect_eq(1);
		pattern.flags()[0]
			.extractors
			.iter()
			.map(|extractor| extractor.name.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["HttpServer", "TuiServer"]);
	}

	/// What `--help` says a flag is, the read enforces: a param is required
	/// exactly when leaving it out fails [`RequestParts::parse_params`], and
	/// the failure names it.
	#[beet_core::test]
	fn help_and_parse_agree_on_required() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct RequiredParams {
			name: String,
			store: StoreUri,
			out: Option<String>,
			release: bool,
			verbose: Option<bool>,
			tags: Vec<String>,
		}
		let fields = ParamContract::of::<RequiredParams>().unwrap();
		fields
			.fields()
			.iter()
			.filter(|field| field.is_required())
			.map(ParamField::key)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["name", "store"]);
		for field in fields.fields() {
			// every required param but `field` supplied
			let args = fields
				.fields()
				.iter()
				.filter(|other| {
					other.is_required() && other.key() != field.key()
				})
				.map(|other| format!("--{}=memory://m", other.flag()))
				.collect::<Vec<_>>()
				.join(" ");
			let parsed =
				Request::from_cli_str(&args).parse_params::<RequiredParams>();
			match field.is_required() {
				true => {
					parsed
						.err()
						.unwrap()
						.to_string()
						.xpect_contains(format!("`--{}`", field.flag()));
				}
				false => {
					parsed.ok().unwrap();
				}
			}
		}
	}

	/// The kind a param is written as: an authored hint, a unit enum's
	/// variants, a list of them repeated, else the type's short name.
	#[beet_core::test]
	fn kinds() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		enum Shape {
			Round,
			SharpEdged,
		}
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct KindParams {
			timeout: core::time::Duration,
			created: Option<Date>,
			label: String,
			shape: Option<Shape>,
			shapes: Vec<Shape>,
		}
		let contract = ParamContract::of::<KindParams>().unwrap();
		let kind = |key: &str| contract.find(key).unwrap().kind();
		kind("timeout").xpect_eq("a unit-suffixed duration, eg \"30s\"");
		kind("created").xpect_eq("a `YYYY-MM-DD` date");
		kind("label").xpect_eq("String");
		kind("shape").xpect_eq("one of: Round, SharpEdged");
		kind("shapes").xpect_eq("each one of: Round, SharpEdged");
	}
}
