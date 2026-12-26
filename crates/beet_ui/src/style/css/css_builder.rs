use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

/// Installs the style system's markup and, under the `css` feature, the css
/// every property writes. Without it the [`CssTokenMap`] stays empty.
#[derive(Default)]
pub struct CssPlugin;

impl Plugin for CssPlugin {
	fn build(&self, app: &mut App) {
		app.init_resource::<CssTokenMap>();
		#[cfg(feature = "css")]
		app.world_mut()
			.resource_mut::<CssTokenMap>()
			.extend(crate::style::properties::token_map());
		// a one-off rule a reader computed, carried through a scene body
		app.register_type::<InlineRule>();
		// an element's own declarations, read by the cascade above every rule
		app.register_type::<InlineTokens>()
			.register_type::<Declarations>();
		// markup, and what it writes of a style: the `<Rule>` tag declares a
		// named rule into the `RuleSet` at build time, the no-code analogue of a
		// typed `Rule` in Rust, and `bx:token` rewrites to an `InlineTokens`,
		// each declaration by its token's name.
		#[cfg(feature = "scene")]
		{
			app.install_types::<beet_scene::prelude::ScenePlugin>()
				.register_type::<DeclaredRule>();
			InlineTokens::register_literal();
			// every style property by its css name, each value type
			// registered so a `<Token type=..>` names it
			app.install(TokenNames::style());
		}
	}
}

#[derive(Clone, Get, SetWith)]
pub struct CssBuilder {
	minify: bool,
	max_iterations: usize,
	format_variables: FormatVariables,
	/// The variables markup reads apart from every rule, ie an inline
	/// drawing's tone fills ([`StyleQuery::markup_variables`]), declared
	/// though no rule reads them.
	markup_variables: HashSet<CssVariable>,
}
impl Default for CssBuilder {
	fn default() -> Self {
		cfg_if! {
			if #[cfg(debug_assertions)] {
				Self {
					minify: false,
					max_iterations: 8,
					format_variables: FormatVariables::Full,
					markup_variables: default(),
				}
			} else {
				Self {
					minify: true,
					max_iterations: 8,
					format_variables: FormatVariables::Hash { min_len: 4 },
					markup_variables: default(),
				}
			}
		}
	}
}

impl CssBuilder {
	/// The builder a page's sheet bakes with, its variables
	/// [short](FormatVariables::short), so whatever writes css into a page
	/// apart from its sheet names each variable as the sheet does.
	pub fn page(minify: bool) -> Self {
		Self::default()
			.with_minify(minify)
			.with_format_variables(FormatVariables::short())
	}

	/// The stylesheet of every rule in `rule_set`, its faces' `@font-face`
	/// rules ([`FontFace`]) first, then its `:root` default.
	pub fn build(
		&self,
		css_map: &CssTokenMap,
		rule_set: &RuleSet,
	) -> Result<String> {
		let sheet = self.build_where(css_map, rule_set, |_| true)?;
		let faces = rule_set
			.font_faces()
			.map(|(_, face)| face.css(self.minify))
			.collect::<Vec<_>>();
		match (faces.is_empty(), self.minify) {
			(true, _) => sheet,
			(false, true) => faces.join("").xtend(sheet),
			(false, false) => format!("\n{}\n{sheet}", faces.join("\n\n")),
		}
		.xok()
	}

	/// [`build`](Self::build) emitting only the rules `keep` admits. Every rule
	/// is still formatted, so variable names resolve exactly as the whole set's
	/// do and a fragment's sheet names the variables its page's sheet declares.
	/// A rule `keep` refuses that has no CSS form is skipped rather than failing
	/// the build: the whole sheet would have failed on it, so there is no page
	/// naming to match.
	pub fn build_where(
		&self,
		css_map: &CssTokenMap,
		rule_set: &RuleSet,
		keep: impl Fn(&Rule) -> bool,
	) -> Result<String> {
		let (formatted, _) = self.format_all(css_map, rule_set, keep)?;
		if self.minify {
			formatted.join("")
		} else {
			String::from("\n").xtend(formatted.join("\n\n"))
		}
		.xok()
	}

	/// The name each variable the whole sheet declares or reads takes in it,
	/// keyed by its full name ([`CssVariable::from_token_key`]): a token's
	/// [fixed name](AsCssRule::fixed_name) where it carries one, else
	/// whatever the [`FormatVariables`] and its collision widening chose.
	pub fn variable_names(
		&self,
		css_map: &CssTokenMap,
		rule_set: &RuleSet,
	) -> Result<HashMap<CssVariable, CssVariable>> {
		let (_, declared) = self.format_all(css_map, rule_set, |_| true)?;
		declared
			.into_iter()
			.map(|(formatted, original)| (original, formatted))
			.collect::<HashMap<_, _>>()
			.xok()
	}

	/// Every rule `keep` admits formatted, and the variable names the
	/// formatting chose, formatted to full, widening the format on a
	/// collision. A fixed name is never formatted: a formatted name
	/// colliding with one widens, and two tokens claiming one refuse the bake.
	fn format_all(
		&self,
		css_map: &CssTokenMap,
		rule_set: &RuleSet,
		keep: impl Fn(&Rule) -> bool,
	) -> Result<(Vec<String>, HashMap<CssVariable, CssVariable>)> {
		css_map.validate_fixed_names()?;
		let (kept, css_rules): (Vec<bool>, Vec<CssRule>) = rule_set
			.iter()
			// rules gated on a query with no CSS condition (`Terminal`) never reach
			// the serialized stylesheet (the charcell cascade applies them instead),
			// nor do entity rules, which have no CSS form and are resolved at
			// runtime against the entity itself.
			.filter(|rule| {
				rule.media().is_none_or(|media| media.as_css().is_some())
					&& !rule.selector().has_entity()
			})
			.filter_map(|rule| {
				let kept = keep(rule);
				match CssRule::from_rule(css_map, rule) {
					// a rule declaring only tokens no sheet holds, an input's,
					// is no rule of the sheet
					Ok(css)
						if css.declarations().is_empty()
							&& !rule.declarations().is_empty() =>
					{
						None
					}
					Ok(css) => Some(Ok((kept, css))),
					Err(err) if kept => Some(Err(err)),
					Err(_) => None,
				}
			})
			.collect::<Result<Vec<_>>>()?
			.into_iter()
			// a page naming no scheme wears the one the system prefers
			.flat_map(|(kept, rule)| {
				let preferred = rule.preferred();
				core::iter::once(rule)
					.chain(preferred)
					.map(move |rule| (kept, rule))
			})
			.unzip();
		let css_rules =
			Self::prune_on_demand(css_map, &self.markup_variables, css_rules);

		// iteration variables
		let mut declared = HashMap::default();
		let mut format_variables = self.format_variables;

		for i in 0..self.max_iterations {
			let names = VariableNames {
				css_map,
				format_variables,
			};
			match css_rules
				.iter()
				.xtry_map(|rule| self.format_rule(names, &mut declared, rule))
			{
				Ok(formatted) => {
					let formatted = formatted
						.into_iter()
						.zip(&kept)
						.filter_map(|(rule, kept)| kept.then_some(rule))
						.collect::<Vec<_>>();
					return (formatted, declared).xok();
				}
				Err(CollisionFound {
					original,
					formatted,
				}) => {
					warn!(
						"Collision found:\n variable: `{original}`\nformated: `{formatted}`\nFormat rules:\n{format_variables:?}\niteration:{i}/{}",
						self.max_iterations
					);
					format_variables = format_variables.increment_widening();
					declared.clear();
				}
			}
		}
		bevybail!(
			"Max iterations reached, unable to resolve variable name collisions\nformatting: {:?}\nmax iterations: {}",
			self.format_variables,
			self.max_iterations
		)
	}
	/// `css_rules` without the declaration of each
	/// [on demand](AsCssRule::on_demand) token neither a rule among them nor
	/// the markup reads, so a sheet declares the palette tones its page uses
	/// and no other. A read is counted across every rule, kept or not, so a
	/// fragment's sheet and its page's agree.
	fn prune_on_demand(
		css_map: &CssTokenMap,
		markup: &HashSet<CssVariable>,
		mut css_rules: Vec<CssRule>,
	) -> Vec<CssRule> {
		let mut read = markup.clone();
		for value in css_rules
			.iter()
			.flat_map(|rule| rule.declarations().values())
		{
			value.read_variables(&mut read);
		}
		// a hand written variable is read by the name it is written with,
		// a fixed one's
		let read = read
			.iter()
			.map(|var| css_map.full_name(var).unwrap_or(var).clone())
			.collect::<HashSet<_>>();
		for rule in &mut css_rules {
			rule.retain_declarations(|key, _| match key {
				CssKey::Variable(var) => {
					!css_map.is_on_demand(var) || read.contains(var)
				}
				CssKey::Property(_) => true,
			});
		}
		css_rules
	}

	fn format_rule(
		&self,
		names: VariableNames,
		declared: &mut HashMap<CssVariable, CssVariable>,
		css_rule: &CssRule,
	) -> Result<String, CollisionFound> {
		// the root of a page naming no scheme
		let unnamed = || {
			format!(
				":root:not(.{}, .{})",
				ColorScheme::Light.class(),
				ColorScheme::Dark.class()
			)
		};
		let is_preferred = css_rule.is_preferred();
		let selector = match is_preferred && css_rule.scheme().is_none() {
			true => unnamed(),
			false => css_rule.selector_to_css(),
		};
		// a direct look outranks every author rule, as a `style` attribute
		// does, and a user's rule every declaration of the document
		let important = match css_rule.origin() {
			RuleOrigin::Direct | RuleOrigin::User => " !important",
			_ => "",
		};
		let mut declarations =
			css_rule.declarations().iter().xtry_map(|(key, value)| {
				Self::format_declaration(names, declared, key, value).map(
					|declaration| match important {
						"" => declaration,
						important => declaration
							.strip_suffix(';')
							.map(|declaration| {
								format!("{declaration}{important};")
							})
							.unwrap_or(declaration),
					},
				)
			})?;

		declarations.sort();

		let rule = if self.minify {
			format!("{} {{ {} }}", selector, declarations.join(" "))
		} else {
			format!(
				"{} {{\n{}\n}}",
				selector,
				declarations
					.into_iter()
					.map(|dec| format!("  {dec}"))
					.collect::<Vec<_>>()
					.join("\n")
			)
		};

		// scope a scheme-gated rule to its scheme's class, stopping at the
		// other's, so a region pinned to the other scheme is left out
		let rule = match css_rule.scheme() {
			None => rule,
			Some(scheme) => self.wrap(
				&format!(
					"@scope ({}) to (.{})",
					match is_preferred {
						true => unnamed(),
						false => format!(".{}", scheme.class()),
					},
					scheme.other().class()
				),
				rule,
			),
		};
		let rule = match css_rule.in_scheme() {
			Some(scheme) if is_preferred => self.wrap(
				&format!("@media (prefers-color-scheme: {})", scheme.keyword()),
				rule,
			),
			_ => rule,
		};
		// gate behind an `@media (…)` at-rule when the rule carries a media query
		// with a CSS equivalent (`Terminal` has none and is filtered out before
		// serialization, so `as_css` returning `None` falls through to the bare rule).
		let rule = match css_rule.media().and_then(|media| media.as_css()) {
			None => rule,
			Some(media) => self.wrap(&format!("@media {media}"), rule),
		};
		// a user agent default sits in a layer, which every unlayered author
		// rule outranks whatever its specificity, as a browser's own does
		match css_rule.origin() {
			RuleOrigin::UserAgent => self.wrap("@layer user-agent", rule),
			_ => rule,
		}
		.xok()
	}

	/// `rule` inside the block of the at-rule `prelude`, ie `@media print`.
	fn wrap(&self, prelude: &str, rule: String) -> String {
		match self.minify {
			true => format!("{prelude}{{{rule}}}"),
			false => {
				let indented = rule
					.lines()
					.map(|line| format!("  {line}"))
					.collect::<Vec<_>>()
					.join("\n");
				format!("{prelude} {{\n{indented}\n}}")
			}
		}
	}

	fn format_declaration(
		names: VariableNames,
		declared: &mut HashMap<CssVariable, CssVariable>,
		key: &CssKey,
		value: &CssValue,
	) -> Result<String, CollisionFound> {
		let key = match key {
			CssKey::Variable(var) => {
				Self::format_var(names, declared, var)?.as_css_key()
			}
			CssKey::Property(prop) => prop.to_string(),
		};
		let value = Self::format_value(names, declared, value)?;
		format!("{}: {};", key, value).xok()
	}

	/// `value` as the sheet writes it, each variable by the name it takes.
	fn format_value(
		names: VariableNames,
		declared: &mut HashMap<CssVariable, CssVariable>,
		value: &CssValue,
	) -> Result<String, CollisionFound> {
		match value {
			CssValue::Variable(var) => {
				Self::format_var(names, declared, var)?.as_css_value().xok()
			}
			CssValue::Expression(expr) => expr.clone().xok(),
			CssValue::Concat(values) => values
				.iter()
				.map(|value| Self::format_value(names, declared, value))
				.collect::<Result<String, _>>(),
		}
	}

	fn format_var(
		names: VariableNames,
		declared: &mut HashMap<CssVariable, CssVariable>,
		original: &CssVariable,
	) -> Result<CssVariable, CollisionFound> {
		// a collision widens the format, which a fixed name never takes, so
		// only the formatted name of the pair moves
		let formatted = names
			.css_map
			.fixed_name(original)
			.cloned()
			.unwrap_or_else(|| names.format_variables.format(original));
		if let Some(prev_original) = declared.get(&formatted) {
			if prev_original != original {
				return Err(CollisionFound {
					original: original.clone(),
					formatted,
				});
			} else {
				// already declared with the same original, return formatted
				return Ok(formatted);
			}
		} else {
			declared.insert(formatted.clone(), original.clone());
			return Ok(formatted);
		}
	}
}

/// How the sheet names a variable: by its fixed name, else by the format.
#[derive(Clone, Copy)]
struct VariableNames<'a> {
	css_map: &'a CssTokenMap,
	format_variables: FormatVariables,
}

struct CollisionFound {
	original: CssVariable,
	formatted: CssVariable,
}

#[derive(Debug, Default, Copy, Clone)]
pub enum FormatVariables {
	#[default]
	Full,
	/// Splits the name by dashes, removing the first
	/// n parts
	Short {
		/// The number of parts to remove
		skip_parts: usize,
	},
	Hash {
		/// Specify the minimum hash length,
		/// this will be extended in the case of collisions
		min_len: usize,
	},
}

impl FormatVariables {
	/// Formats variables shortening the full name by its lexicon's three
	/// parts:
	/// - `--org-beet-ui-on-primary`
	/// becomes
	/// - `--on-primary`
	pub fn short() -> Self { Self::Short { skip_parts: 3 } }

	/// Widens the formatting rules,
	/// - Hash: increment min_len
	/// - Short: decrement skip_parts
	/// - Full: remains the same
	fn increment_widening(&self) -> Self {
		match self {
			Self::Full => Self::Full,
			Self::Short { skip_parts } => Self::Short {
				skip_parts: skip_parts.saturating_sub(1),
			},
			Self::Hash { min_len } => Self::Hash {
				min_len: *min_len + 1,
			},
		}
	}

	fn format(&self, name: &CssVariable) -> CssVariable {
		match self {
			Self::Full => name.clone(),
			Self::Short { skip_parts } => name
				.0
				.split('-')
				.skip(*skip_parts)
				.collect::<Vec<_>>()
				.join("-")
				.xmap(CssVariable),
			// stable, so a server and a wasm built for release name it alike
			Self::Hash { min_len } => {
				format!("{:016x}", digest_ext::stable_u64(name.0.as_bytes()))
					[..(*min_len).min(16)]
					.to_string()
					.xmap(CssVariable)
			}
		}
	}
}

/// The left hand side of a css declaration
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CssKey {
	/// A variable, ie `--color-primary`
	Variable(CssVariable),
	/// A css property, ie `background-color`
	Property(SmolStr),
}

impl CssKey {
	pub fn static_property(name: &'static str) -> Self {
		Self::Property(SmolStr::new_static(name))
	}

	/// The key as a sheet writes it, a variable by the name `names` gives
	/// its full name, else by its full name.
	pub fn format(&self, names: &HashMap<CssVariable, CssVariable>) -> String {
		match self {
			CssKey::Variable(var) => names.get(var).unwrap_or(var).as_css_key(),
			CssKey::Property(prop) => prop.to_string(),
		}
	}
}
impl From<CssVariable> for CssKey {
	fn from(var: CssVariable) -> Self { Self::Variable(var) }
}

impl core::fmt::Display for CssKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			CssKey::Variable(var) => var.as_css_key().fmt(f),
			CssKey::Property(prop) => prop.fmt(f),
		}
	}
}

/// A css variable, the inner string
/// is stored without the leading `--`
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CssVariable(String);

impl CssVariable {
	/// The variable `name`, written without its leading `--`, ie
	/// `org-beet-ui-primary`.
	pub fn new(name: impl Into<String>) -> Self { Self(name.into()) }
	/// The variable a token is when it names none of its own: its key kebab
	/// cased, so `org.beet.ui#onPrimary` is `--org-beet-ui-on-primary`.
	pub fn from_token_key(token_key: &TokenKey) -> Self {
		use heck::ToKebabCase;
		Self(token_key.to_string().to_kebab_case())
	}
	/// The variable the field at `path` of the typed record `R` is: `--`, its
	/// NSID and each segment of `path` (a [`FieldPath`] in its dotted
	/// spelling), every separator a hyphen, so `primary.[40]` of
	/// `org.beet.ui#themeTones` is `--org-beet-ui-themeTones-primary-40`.
	/// Mechanical, so a script computes it and every build agrees.
	pub fn of_field<R: LexiconDef>(path: &str) -> Self {
		FieldPath::parse(path)
			.iter()
			.fold(R::DEF.as_str().replace(['.', '#'], "-"), |name, segment| {
				format!("{name}-{segment}")
			})
			.xmap(Self)
	}
	pub fn as_css_key(&self) -> String { self.to_string() }
	pub fn as_css_value(&self) -> String { format!("var({})", self) }
	pub fn with_suffix(&self, suffix: impl Into<SmolStr>) -> Self {
		Self(format!("{}-{}", self.0, suffix.into()))
	}
}
impl core::fmt::Display for CssVariable {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "--{}", self.0)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::style;
	use crate::style::material::*;
	use crate::style::properties::*;

	/// A hashed variable is the stable digest's hex, padded, so a release
	/// server and a release wasm name it alike and a short id keeps its width.
	#[beet_core::test]
	fn hashed_variables_are_stable() {
		let variable = CssVariable("--org-beet-ui-primary".into());
		let full =
			format!("{:016x}", digest_ext::stable_u64(variable.0.as_bytes()));
		FormatVariables::Hash { min_len: 16 }
			.format(&variable)
			.0
			.xpect_eq(full.clone());
		FormatVariables::Hash { min_len: 4 }
			.format(&variable)
			.0
			.xpect_eq(full[..4].to_string());
	}

	/// A record whose fields the tokens below are.
	#[derive(LexiconDef)]
	struct Swatch;

	/// A record whose def id spells the tail of `PlainTint`'s full variable
	/// name.
	#[derive(LexiconDef)]
	#[lexicon_def(def = "beet.ui.plain")]
	struct BuilderTests;

	css_variable!(Claimed, Color, record = Swatch, field = "color");
	css_variable!(AlsoClaimed, Color, record = Swatch, field = "color");
	css_variable!(PlainTint, Color);
	css_variable!(TakesPlain, Color, record = BuilderTests, field = "tint");

	/// A sheet declaring each of `tokens` black on `:root`.
	fn bake(
		css_map: CssTokenMap,
		tokens: Vec<Token>,
		format_variables: FormatVariables,
	) -> Result<String> {
		let rule_set = tokens
			.into_iter()
			.fold(RuleSet::default(), |rule_set, token| {
				rule_set.with_value(token, Color::BLACK).unwrap()
			});
		test_builder()
			.with_format_variables(format_variables)
			.build(&css_map, &rule_set)
	}

	/// A field's variable is its record's NSID and the field path, every
	/// separator a hyphen.
	#[beet_core::test]
	fn names_a_field_by_its_address() {
		CssVariable::of_field::<Swatch>("tint.[40]")
			.to_string()
			.xpect_eq("--org-beet-ui-swatch-tint-40");
	}

	/// A formatted name equal to a fixed one widens, the fixed one kept.
	#[beet_core::test]
	fn formatted_collision_widens_past_fixed() {
		let full = CssVariable::from_token_key(&TokenKey::of::<PlainTint>());
		// the shortening leaving the last four parts, `beet-ui-plain-tint`
		let skip_parts = full.0.split('-').count() - 4;
		let css = bake(
			CssTokenMap::default().insert(PlainTint).insert(TakesPlain),
			vec![PlainTint.into(), TakesPlain.into()],
			FormatVariables::Short { skip_parts },
		)
		.unwrap();
		css.xref()
			.xpect_contains("--beet-ui-plain-tint: ")
			.xpect_contains("--org-beet-ui-plain-tint: ");
	}

	/// An input token writes no css, and a rule declaring nothing else is
	/// no rule of the sheet.
	#[beet_core::test]
	fn an_input_token_writes_no_css() {
		let mut app = App::new();
		app.add_plugins((CssPlugin, IntentPlugin));
		let rule_set = RuleSet::default()
			.with_rule(
				Rule::tag("button")
					.with_value(Activate, ControlBinding::new("Enter")),
			)
			.with_rule(
				Rule::tag("a")
					.with_value(Activate, ControlBinding::new("Space"))
					.with_value(style::properties::OpacityProp, 0.5_f32),
			);
		let css = test_builder()
			.build(app.world().resource::<CssTokenMap>(), &rule_set)
			.unwrap();
		css.contains("button").xpect_false();
		css.xref().xpect_contains("opacity: 0.5");
	}

	/// An outline states its style, which css would default to none, so a
	/// width alone draws.
	#[beet_core::test]
	fn an_outline_width_is_drawn_solid() {
		let mut app = App::new();
		app.add_plugins(CssPlugin);
		let rule_set = RuleSet::default().with_rule(
			Rule::tag("button")
				.with_value(style::properties::OutlineWidth, Length::Px(2.)),
		);
		test_builder()
			.build(app.world().resource::<CssTokenMap>(), &rule_set)
			.unwrap()
			.xref()
			.xpect_contains("outline-width: 2px")
			.xpect_contains("outline-style: solid");
	}

	/// Two tokens claiming one fixed name refuse the bake.
	#[beet_core::test]
	fn refuses_a_fixed_name_claimed_twice() {
		bake(
			CssTokenMap::default().insert(Claimed).insert(AlsoClaimed),
			vec![Claimed.into()],
			FormatVariables::Full,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"two tokens claim the css name `--org-beet-ui-swatch-color`",
		);
	}

	fn test_builder() -> CssBuilder {
		CssBuilder::default()
			.with_minify(false)
			.with_format_variables(FormatVariables::Full)
	}

	#[beet_core::test]
	fn test_color() {
		let mut world = CorePlugin::world();

		world.insert_resource(
			CssTokenMap::default()
				.insert(colors::OnPrimary)
				.with_extend(ThemeTones::token_map())
				.insert(style::properties::ForegroundColor),
		);

		let root = world
			.global_mut()
			.insert((RuleSet::default()
				.with_token(colors::OnPrimary, tones::Primary20)
				.unwrap()
				.with_value(tones::Primary20, Color::srgb(0., 1., 0.))
				.unwrap()
				.with_rule(
					Rule::new()
						.with_selector(Selector::class("color-primary"))
						.with_token(
							style::properties::ForegroundColor,
							colors::OnPrimary,
						)
						.unwrap(),
				),))
			.id();
		let _css = world
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(root, &test_builder())
			})
			.xunwrap()
			.xpect_snapshot();
		// println!("{_css}");
	}
	#[beet_core::test]
	fn test_color_role() {
		let mut world = CorePlugin::world();

		world.insert_resource(
			CssTokenMap::default()
				.insert(colors::Primary)
				.insert(colors::OnPrimary)
				.with_extend(ThemeTones::token_map())
				.insert(colors::PrimaryRole)
				.insert(ColorRoleProps),
		);

		let root = world
			.global_mut()
			.insert((RuleSet::default()
				.with_token(colors::Primary, tones::Primary80)
				.unwrap()
				.with_token(colors::OnPrimary, tones::Primary20)
				.unwrap()
				.with_value(colors::PrimaryRole, ColorRole {
					background: colors::Primary.into(),
					foreground: colors::OnPrimary.into(),
				})
				.unwrap()
				.with_value(tones::Primary80, Color::srgb(0., 0.8, 0.))
				.unwrap()
				.with_value(tones::Primary20, Color::srgb(0., 0.2, 0.))
				.unwrap()
				.with_rule(
					Rule::new()
						.with_selector(Selector::class("primary-role"))
						.with_token(ColorRoleProps, colors::PrimaryRole)
						.unwrap(),
				),))
			.id();
		world
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(root, &test_builder())
			})
			.xunwrap()
			.xpect_snapshot();
	}

	/// A scheme's rule applies under its class and, where the page names no
	/// scheme, where the system prefers it, a rule it gates the same.
	#[beet_core::test]
	fn a_page_naming_no_scheme_follows_the_system() {
		let mut world = CorePlugin::world();
		world.insert_resource(
			CssTokenMap::default().insert(style::properties::ForegroundColor),
		);
		let color = |rule: Rule| {
			rule.with_value(style::properties::ForegroundColor, Color::BLACK)
		};
		let root =
			world
				.global_mut()
				.insert((RuleSet::default().with_rules([
					color(Rule::new().with_selector(Selector::class(
						ColorScheme::Dark.class(),
					))),
					color(Rule::tag("em").with_scheme(ColorScheme::Light)),
				]),))
				.id();
		world
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(root, &test_builder())
			})
			.unwrap()
			.xpect_contains("\n.dark-scheme {\n  color: ")
			.xpect_contains(
				"@media (prefers-color-scheme: dark) {\n  :root:not(.light-scheme, .dark-scheme) {\n    color: ",
			)
			.xpect_contains(
				"@media (prefers-color-scheme: light) {\n  @scope (:root:not(.light-scheme, .dark-scheme)) to (.dark-scheme) {\n    em {\n",
			);
	}

	/// A user agent rule serializes inside `@layer user-agent`, its `@media`
	/// within it, and a direct rule's declarations are `!important`.
	#[beet_core::test]
	fn layers_and_marks_origins() {
		let mut world = CorePlugin::world();
		world.insert_resource(
			CssTokenMap::default().insert(style::properties::ForegroundColor),
		);
		let color = |rule: Rule| {
			rule.with_value(style::properties::ForegroundColor, Color::BLACK)
		};
		let root = world
			.global_mut()
			.insert((RuleSet::default().with_rules([
				color(Rule::tag("p").with_origin(RuleOrigin::UserAgent)),
				color(
					Rule::tag("em")
						.with_origin(RuleOrigin::UserAgent)
						.with_media(MediaQuery::Print),
				),
				color(Rule::class("look").with_origin(RuleOrigin::Direct)),
				color(Rule::class("theme")),
			]),))
			.id();
		world
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(root, &test_builder())
			})
			.unwrap()
			.xpect_contains("@layer user-agent {\n  p {\n    color: ")
			.xpect_contains("@layer user-agent {\n  @media print {\n    em {\n")
			.xpect_contains(" !important;\n}")
			.xpect_contains(".theme {\n  color: ")
			.xnot()
			.xpect_contains("@layer user-agent {\n  .theme");
	}

	/// A fragment's sheet carries only the rules selecting its classes, each
	/// formatted exactly as the whole sheet formats it, and skips a rule
	/// outside it with no CSS form, which fails the whole sheet.
	#[beet_core::test]
	fn selecting_matches_the_whole_sheet() {
		let mut world = CorePlugin::world();
		world.insert_resource(
			CssTokenMap::default()
				.insert(colors::OnPrimary)
				.with_extend(ThemeTones::token_map())
				.insert(style::properties::ForegroundColor),
		);
		let rule = |class: &str| {
			Rule::new()
				.with_selector(Selector::class(class))
				.with_token(
					style::properties::ForegroundColor,
					colors::OnPrimary,
				)
				.unwrap()
		};
		let root = world
			.global_mut()
			.insert((RuleSet::default()
				.with_token(colors::OnPrimary, tones::Primary20)
				.unwrap()
				.with_value(tones::Primary20, Color::srgb(0., 1., 0.))
				.unwrap()
				.with_rule(rule("kept"))
				.with_rule(rule("other")),))
			.id();
		let whole = |world: &mut World| {
			world.with_state::<StyleQuery, _>(|query| {
				query.build_css(root, &test_builder())
			})
		};
		let fragment = |world: &mut World| {
			world
				.with_state::<StyleQuery, _>(|query| {
					query.build_css_selecting(
						root,
						&test_builder(),
						&HashSet::from_iter([SmolStr::new("kept")]),
					)
				})
				.unwrap()
		};
		let kept = fragment(&mut world);
		kept.xref()
			.xpect_contains(".kept")
			.xnot()
			.xpect_contains(".other")
			.xnot()
			.xpect_contains(":root");
		whole(&mut world).unwrap().xpect_contains(kept.trim());
		world.get_mut::<RuleSet>(root).unwrap().insert_rule(
			Rule::new()
				.with_selector(Selector::class("broken"))
				.with_token(ColorRoleProps, colors::PrimaryRole)
				.unwrap(),
		);
		whole(&mut world).is_err().xpect_true();
		fragment(&mut world).xpect_eq(kept);
	}
}
