//! [`ToneToken`], a design token a document declares as one tone of its
//! theme's palette.
use crate::prelude::*;
use crate::style::Paint;
use crate::style::material::*;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// A design token holding one tone of a palette of the [`Theme`] in scope,
/// so it follows the theme, declared in markup and bound by its name
/// wherever a design token is ([`DesignTokens::bind`]): a `<Rule>`, a
/// `bx:style`, an [`InlineStyle`] and a [`Paint`].
///
/// ```html
/// <ToneToken name="LogoOld" palette=Primary tone=24/>
/// <ToneToken name="LogoOld" palette=Primary tone=45 scheme="dark"/>
/// <Rule class="logo-part" fill="$token:LogoOld"/>
/// ```
///
/// It is scoped as a `<Rule>` is: it lands in its nearest scope's
/// [`RuleSet`] as a rule selecting every element, gated on its `scheme`
/// where it names one, so it applies under that scope alone, and goes with
/// its entity. Of two declaring one name the later wins, as between two
/// rules, so a token declared for both schemes then again for `dark` is
/// the dark one in a dark scheme. Its color is the scope's [`ThemeTones`] at
/// its palette and tone, written again as they change. Declared under a
/// Material name, ie `Primary`, it shadows that token under its scope.
///
/// Each target reads it as any other token: the web sheet declares its
/// variable, named by its [`FormatVariables`](crate::style::FormatVariables),
/// and the terminal and a raster resolve it through the cascade. A binding
/// naming a token no scope it reads declares is refused by name.
#[derive(Debug, Clone, PartialEq, Component, Reflect, SetWith)]
#[reflect(Component)]
#[component(on_insert = ToneToken::on_insert(), on_discard = ToneToken::on_discard())]
pub struct ToneToken {
	/// The name it is bound by, ie `LogoOld`.
	pub name: SmolStr,
	/// The palette its tone is of.
	pub palette: ThemePalette,
	/// The tone, 0 black to 100 white.
	pub tone: u8,
	/// The scheme it is declared for, both where `None`.
	#[reflect(default)]
	#[set_with(unwrap_option)]
	pub scheme: Option<ColorScheme>,
}

impl ToneToken {
	/// The token `name` declared as `tone` of `palette`, in both schemes.
	pub fn new(
		name: impl Into<SmolStr>,
		palette: ThemePalette,
		tone: u8,
	) -> Self {
		Self {
			name: name.into(),
			palette,
			tone,
			scheme: None,
		}
	}

	/// The token it declares, the Material one where its name is one's.
	///
	/// # Errors
	/// Errors where its name is no token name ([`DesignTokens::declared`]).
	pub fn token(&self) -> Result<Token> {
		match DesignTokens::get(&self.name) {
			Some(token) => token.clone().xok(),
			None => DesignTokens::declared(&self.name),
		}
	}

	/// The rule declaring it for `entity`, its color the tone of the theme
	/// in scope.
	fn rule(&self, world: &World, entity: Entity) -> Result<Rule> {
		let rule = Rule::new()
			.with_selector(Selector::Any)
			.with_value_untyped(
				self.token()?,
				Self::tone(world, entity, self.palette, self.tone)?,
			)?;
		match self.scheme {
			Some(scheme) => rule.with_scheme(scheme),
			None => rule,
		}
		.xok()
	}

	/// `tone` of `palette` in the theme `entity` is under.
	fn tone(
		world: &World,
		entity: Entity,
		palette: ThemePalette,
		tone: u8,
	) -> Result<Color> {
		let no_theme = || {
			bevyhow!(
				"no theme applies to {entity}: `MaterialStylePlugin` installs the global one"
			)
		};
		let theme = AncestorQuery::world_entity::<Theme>(world, entity)
			.ok_or_else(no_theme)?;
		if let Some(tones) = world.get::<ThemeTones>(theme) {
			return tones.tone(palette, tone).xok();
		}
		// a theme spawned beside it has its tones once its insert flushes
		world
			.get::<Theme>(theme)
			.map(|theme| ThemeTones::new(theme).tone(palette, tone))
			.ok_or_else(no_theme)
	}

	/// Declares `entity`'s token in its nearest scope's rule set, replacing
	/// what it declared before.
	fn declare(world: &mut DeferredWorld, entity: Entity) -> Result {
		let Some(rule) = world
			.get::<Self>(entity)
			.map(|token| token.rule(world, entity))
			.transpose()?
		else {
			return Ok(());
		};
		match RuleSet::scope_mut(world, entity) {
			Some(mut rules) => rules.replace_owned(entity, rule),
			None => world.commands().queue(move |world: &mut World| {
				world
					.global_mut()
					.get_or_init::<RuleSet>()
					.replace_owned(entity, rule);
			}),
		}
		Ok(())
	}

	fn on_insert() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			// synchronously, as a `<Rule>` lands, so a sheet baked later in
			// the same build reads it
			if let Err(err) = Self::declare(&mut world, cx.entity) {
				world.commands().handle_command_error::<Self>(err);
			}
		}
	}

	fn on_discard() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			// as a `<Rule>` goes, wherever it landed
			world.commands().queue(move |world: &mut World| {
				if world.get::<Self>(cx.entity).is_none() {
					RuleSet::remove_owned_anywhere(world, cx.entity);
				}
			});
		}
	}

	/// Whether a token was edited or the tones of any theme changed, so
	/// [`Self::redeclare`] has work.
	pub(crate) fn needs_redeclare(
		tokens: Query<(), Changed<ToneToken>>,
		tones: Query<(), Changed<ThemeTones>>,
		declared: Query<(), With<ToneToken>>,
	) -> bool {
		!declared.is_empty() && (!tokens.is_empty() || !tones.is_empty())
	}

	/// System: declares every token again, its color the tone its theme now
	/// holds.
	pub(crate) fn redeclare(world: &mut World) {
		let entities = world
			.query_filtered::<Entity, With<Self>>()
			.iter(world)
			.collect::<Vec<_>>();
		let mut world = DeferredWorld::from(world);
		for entity in entities {
			if let Err(err) = Self::declare(&mut world, entity) {
				world.commands().handle_command_error::<Self>(err);
			}
		}
	}

	/// System: refuses a binding to a declared token that no scope it
	/// reads declares, naming it, among the inline styles and rule sets
	/// changed since its last run.
	pub(crate) fn check_bindings(
		rules: RuleSetQuery,
		styles: Query<(Entity, &InlineStyle), Changed<InlineStyle>>,
		rule_sets: Query<(Entity, &RuleSet), Changed<RuleSet>>,
	) -> Result {
		let mut memo = CascadeMemo::default();
		let bound = styles
			.iter()
			.flat_map(|(entity, style)| {
				style
					.declarations
					.values()
					.map(move |value| (entity, value))
			})
			.chain(rule_sets.iter().flat_map(|(entity, rule_set)| {
				rule_set
					.iter()
					.flat_map(|rule| rule.declarations().values())
					.map(move |value| (entity, value))
			}));
		for (entity, value) in bound {
			for token in Self::declared_bindings(value) {
				if !rules.declares(entity, token.key(), &mut memo) {
					bevybail!(
						"`$token:{name}` names no design token: no `<ToneToken name=\"{name}\"/>` is declared in the scope of {entity}",
						name = token.key().name()
					);
				}
			}
		}
		Ok(())
	}

	/// Each declared token `value` binds, itself or in its paint.
	fn declared_bindings(value: &TokenValue) -> Vec<Token> {
		match value {
			TokenValue::Token(token) => vec![token.clone()],
			TokenValue::Value(value) => value
				.into_typed::<Paint>()
				.map(|paint| paint.tokens().into_iter().cloned().collect())
				.unwrap_or_default(),
		}
		.into_iter()
		.filter(|token| DesignTokens::is_declared(token.key()))
		.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::*;
	use crate::style::properties::*;
	use crate::style::*;
	use beet_core::prelude::*;

	/// A world wearing the material tones, errors recorded rather than
	/// raised.
	fn world() -> World {
		let mut world = MaterialStylePlugin::world();
		RaisedErrors::record(&mut world);
		world
	}

	/// An element of `classes` under `parent`.
	fn div(
		world: &mut World,
		parent: Option<Entity>,
		classes: &[&str],
	) -> Entity {
		let mut entity = world.spawn((
			Element::new("div"),
			Classes::new(classes.iter().copied()),
		));
		if let Some(parent) = parent {
			entity.insert(ChildOf(parent));
		}
		entity.id()
	}

	/// The color the terminal's cascade resolves `name` to for `entity`.
	fn resolved(
		world: &mut World,
		entity: Entity,
		name: &str,
	) -> Option<Color> {
		world.run_schedule(PostParseTree);
		let token = DesignTokens::declared(name).unwrap();
		world.with_state::<RuleSetQuery, _>(|rules| {
			rules
				.resolve_untyped(entity, &token, &mut CascadeMemo::default())?
				.into_serde::<Color>()
				.ok()
		})
	}

	/// The sheet `entity`'s page bakes.
	fn css(world: &mut World, entity: Entity) -> String {
		world
			.with_state::<StyleQuery, _>(|style| {
				style.build_css(entity, &CssBuilder::page(false))
			})
			.unwrap()
	}

	/// `tone` of the primary palette in the theme `entity` is under.
	fn primary(world: &World, entity: Entity, tone: u8) -> Color {
		ThemeTones::of(world, entity)
			.unwrap()
			.tone(ThemePalette::Primary, tone)
	}

	/// `color` as a sheet writes it.
	fn css_color(color: Color) -> String {
		color.as_css_value().unwrap().to_string()
	}

	/// Declared in markup and bound by a rule, the web sheet declares its
	/// variable and the rule reads it, and the terminal resolves the tone.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn declares_a_tone_on_both_targets() {
		use beet_scene::prelude::*;
		let mut world = world();
		let body = BsxParser::body(
			&world,
			r#"
			<ToneToken name="LogoOld" palette=Primary tone=24/>
			<Rule class="leaf" background-color="$token:LogoOld"/>
			<div class="leaf"/>"#,
		)
		.unwrap();
		let root = world.spawn_template(body).unwrap().id();
		let leaf = world
			.query::<(Entity, &Element)>()
			.iter(&world)
			.find(|(_, element)| element.tag() == "div")
			.unwrap()
			.0;
		let tone = primary(&world, root, 24);
		css(&mut world, root)
			.xpect_contains(format!(
				"--declared-logo-old: {};",
				css_color(tone)
			))
			.xpect_contains("background-color: var(--declared-logo-old);");
		resolved(&mut world, leaf, "LogoOld").xpect_eq(Some(tone));
		RaisedErrors::take().xpect_empty();
	}

	/// A token applies under the scope declaring it alone, and goes with its
	/// entity.
	#[beet_core::test]
	fn scopes_to_its_subtree() {
		let mut world = world();
		let theme = Theme {
			color: Color::srgb_u8(0x00, 0x6c, 0x4f),
			..default()
		};
		let declaring = world.spawn(theme.clone()).id();
		let token = world
			.spawn((
				ToneToken::new("LogoOld", ThemePalette::Primary, 24),
				ChildOf(declaring),
			))
			.id();
		let inside = div(&mut world, Some(declaring), &[]);
		let other = world.spawn(theme).id();
		let outside = div(&mut world, Some(other), &[]);
		let tone = primary(&world, declaring, 24);
		resolved(&mut world, inside, "LogoOld").xpect_eq(Some(tone));
		resolved(&mut world, outside, "LogoOld").xpect_none();
		world.entity_mut(token).despawn();
		resolved(&mut world, inside, "LogoOld").xpect_none();
	}

	/// A token declared for both schemes then again for one is that one's
	/// tone in it, on both targets.
	#[beet_core::test]
	fn declares_per_scheme() {
		let mut world = world();
		world.spawn(ToneToken::new("LogoOld", ThemePalette::Primary, 24));
		world.spawn(
			ToneToken::new("LogoOld", ThemePalette::Primary, 45)
				.with_scheme(ColorScheme::Dark),
		);
		let light = div(&mut world, None, &["light-scheme"]);
		let light_leaf = div(&mut world, Some(light), &[]);
		let dark = div(&mut world, None, &["dark-scheme"]);
		let dark_leaf = div(&mut world, Some(dark), &[]);
		let (old, dark_old) =
			(primary(&world, light, 24), primary(&world, light, 45));
		resolved(&mut world, light_leaf, "LogoOld").xpect_eq(Some(old));
		resolved(&mut world, dark_leaf, "LogoOld").xpect_eq(Some(dark_old));
		css(&mut world, light)
			.xpect_contains(format!("--declared-logo-old: {};", css_color(old)))
			.xpect_contains("@scope (.dark-scheme) to (.light-scheme)")
			.xpect_contains(format!(
				"--declared-logo-old: {};",
				css_color(dark_old)
			));
	}

	/// A theme changing in place recolors the tokens declared under it.
	#[beet_core::test]
	fn follows_the_theme() {
		let mut world = world();
		world.spawn(ToneToken::new("LogoOld", ThemePalette::Primary, 24));
		let leaf = div(&mut world, None, &[]);
		let before = resolved(&mut world, leaf, "LogoOld").unwrap();
		world.global_mut().get_mut::<Theme>().unwrap().primary =
			Some(Color::srgb_u8(0x9c, 0x1f, 0x4a));
		let after = resolved(&mut world, leaf, "LogoOld").unwrap();
		after.xpect_eq(primary(&world, leaf, 24));
		(before != after).xpect_true();
	}

	/// A binding naming a token no scope declares is refused by name, as is
	/// a declaration under no token name.
	#[beet_core::test]
	fn refuses_an_unknown_name() {
		let mut world = world();
		world.spawn((
			Element::new("div"),
			InlineStyle::default()
				.with(
					BackgroundColor,
					TokenValue::Token(
						DesignTokens::declared("LogoNew").unwrap(),
					),
				)
				.unwrap(),
		));
		world.run_schedule(PostParseTree);
		RaisedErrors::take()
			.into_iter()
			.map(|fault| fault.to_string())
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_contains("`$token:LogoNew` names no design token");
		world.spawn(ToneToken::new("logo-new", ThemePalette::Primary, 24));
		world.flush();
		RaisedErrors::take()
			.into_iter()
			.map(|fault| fault.to_string())
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_contains("`logo-new` is no token name");
	}
}
