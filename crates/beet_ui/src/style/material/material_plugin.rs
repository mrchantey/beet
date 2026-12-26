use crate::prelude::*;
use crate::style::material::*;
use crate::style::*;
use beet_core::prelude::*;

/// A theme: the key colors seeding the Material palettes plus the default
/// [`ColorScheme`] for non-web targets, scoped by ancestry like the
/// [`RuleSet`] it colors.
///
/// [`Theme::color`] is the seed every unset key derives from, so a bare
/// `Theme { color: .. }` generates a whole palette from one brand color. A
/// brand that has picked its own key colors overrides them individually, and
/// the neutral key is split per mode so a light scheme can be cream while its
/// dark twin is a near-black of its own (see [`ThemeTones`]). The scheme is
/// the default a non-html target (the terminal) falls back to when neither a
/// request nor its user pins one, a terminal session's `--color-scheme`
/// being its own layer ([`UserTheme`]) and never this.
///
/// # Scope
///
/// A theme covers the subtree of the entity carrying it, read through
/// `AncestorQuery<&Theme>` from the entity that asks, and the global entity's
/// covers every tree declaring none: [`MaterialStylePlugin`] installs the
/// global palette ([`Theme::default`]), and a missing theme is an error. Declared in markup as a spread on the root of what it themes,
/// ie `<CliServer {Theme{color: "#006c4f", secondary: "#f028a8"}}>`, or
/// inserted in Rust. It requires a [`RuleSet`] of its own, the layer its
/// [`ThemeTones`] write their `:root` tones into, so the web css bake, the
/// charcell cascade and every reader of the tones recolor from the same keys,
/// under that subtree alone.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, PaintFields)]
#[require(RuleSet)]
pub struct Theme {
	/// The seed color every unset palette key derives from.
	pub color: Color,
	/// The key color of the primary palette, the brand's dominant accent.
	pub primary: Option<Color>,
	/// The key color of the secondary palette, the supporting accent.
	pub secondary: Option<Color>,
	/// The key color of the tertiary palette, the contrasting accent.
	pub tertiary: Option<Color>,
	/// The key color seeding light-scheme surfaces and dark-scheme inverse
	/// surfaces.
	pub neutral_light: Option<Color>,
	/// The key color seeding dark-scheme surfaces and light-scheme inverse
	/// surfaces.
	pub neutral_dark: Option<Color>,
	/// The key color of the neutral variant palette, the outlines and the
	/// medium-emphasis surfaces.
	pub neutral_variant: Option<Color>,
	/// The key color of the error palette.
	pub error: Option<Color>,
	/// The default color scheme of non-web targets under this scope.
	pub scheme: ColorScheme,
}

impl PaintFields for Theme {
	/// The scheme is a class of the page, laid in its head before it paints.
	const PAINTED: &'static [&'static str] = &["scheme"];
}

/// The global palette, the one a runtime renders until a package declares its
/// own: a plain blue seed, deliberately generic so a package wants to change
/// it, its surfaces near-neutral with a faint blue cast.
impl Default for Theme {
	fn default() -> Self {
		Self {
			color: palettes::tailwind::BLUE_600.into(),
			primary: None,
			secondary: None,
			tertiary: None,
			neutral_light: None,
			neutral_dark: None,
			neutral_variant: None,
			error: None,
			scheme: ColorScheme::Dark,
		}
	}
}

impl Theme {
	/// The theme `entity` resolves by ancestry, for code holding a `&World`.
	///
	/// ## Errors
	/// Errors when nothing in its lineage, the global entity included, carries
	/// one, ie a world without [`MaterialStylePlugin`].
	pub fn of(world: &World, entity: Entity) -> Result<&Self> {
		AncestorQuery::world_get::<Self>(world, entity).ok_or_else(|| {
			bevyhow!(
				"no theme applies to {entity}: `MaterialStylePlugin` installs the global one"
			)
		})
	}
}

/// The colors a browser tints its own chrome with, ie the mobile address bar,
/// one per scheme, as hex.
///
/// Read by everything naming the brand to a browser rather than to the page's
/// own css: `<Head>`'s `theme-color` metas and the icon set's web app
/// manifest, so the two cannot disagree.
pub struct ThemeTints {
	/// The light scheme's primary tone, the brand's key color itself where the
	/// key sits at the palette's tone 40, as a brand color usually does.
	pub light: SmolStr,
	/// The dark scheme's primary container, the deep brand tone a dark page
	/// wears without a bright bar above it, where its primary is a pastel.
	pub dark: SmolStr,
}

impl ThemeTints {
	/// The tints `tones` resolve to.
	pub fn new(tones: &ThemeTones) -> Result<Self> {
		let hex = |scheme: ColorScheme, role: Token| -> Result<SmolStr> {
			tones
				.resolve(scheme, role)?
				.to_srgba()
				.to_hex()
				.xmap(SmolStr::from)
				.xok()
		};
		Self {
			light: hex(ColorScheme::Light, colors::Primary.into())?,
			dark: hex(ColorScheme::Dark, colors::PrimaryContainer.into())?,
		}
		.xok()
	}
}

/// Installs the Material rule set into the global entity's [`RuleSet`] and
/// the global palette, [`Theme::default`], which a subtree overrides by
/// carrying its own.
#[derive(Default)]
pub struct MaterialStylePlugin;

impl Plugin for MaterialStylePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(TokenPlugin, CssPlugin)>()
			.register_type::<(Theme, ThemeTones, DeclaredToken, ThemeKeys, UserScheme)>(
			)
			.add_observer(derive_on_insert);
		// Extend the global rule set rather than replacing it, so the prose
		// `default_element_rules` seeded by `StylePlugin` (em → italic, h1 →
		// bold, code/a → inline, …) survive alongside the Material rules. The
		// color-DEPENDENT `:root` tones are written per theme by
		// `rebuild_theme_tones`; only the color-INDEPENDENT half
		// (scheme/opacity/typography/geometry/motion) merges in here.
		let mut rules = app.world_mut().global_mut().get_or_init::<RuleSet>();
		rules
			.default_rule_mut()
			.push_declarations(scheme_independent_declarations());
		rules.extend_rules(default_material_rules());
		#[cfg(feature = "css")]
		app.world_mut()
			.resource_mut::<CssTokenMap>()
			.extend(default_token_map());

		// Derive each theme's `ThemeTones`, then its layer's `:root` tones from
		// them, on every change: an insert or a late `<Theme>` patch derives at
		// once (`derive_on_insert`), so a derived file naming the tones reads
		// them current, and a mutation in place at the next of two schedules,
		// one source of truth (`ThemeTones`):
		// - `PostParseTree` before the cascade reads the rule set — recolors the
		//   charcell render (every terminal render runs this schedule on demand).
		// - `PreUpdate` — recolors a pure-web build, whose HTML/CSS bake does not
		//   run `PostParseTree`, before the first request reads the rule set.
		// then the tokens a document declares checked, each binding against
		// what its scope declares
		let tones = || {
			(
				derive_theme_tones,
				rebuild_theme_tones,
				UserScopes::derive,
				UserScheme::follow.before(crate::style::sync_color_scheme),
				DeclaredToken::declare_bound,
				DeclaredToken::check_declarations,
				DeclaredToken::check_bindings,
			)
				.chain()
		};
		app.add_systems(PostParseTree, tones().before(ResolveStylesSet))
			.add_systems(PreUpdate, tones());
		// install the global palette, whose insert observer derives the tones
		// into the global layer at once, before any schedule runs (eg a
		// `with_state` style query, or a web bake on the very first request)
		if app.world().global().get::<Theme>().is_none() {
			app.world_mut().global_mut().insert(Theme::default());
		}
		app.world_mut().flush();
	}
}

/// Compute the [`ThemeTones`] of every theme changed since the last run,
/// leaving an unchanged result untouched so nothing downstream re-runs.
fn derive_theme_tones(
	mut commands: Commands,
	mut themes: Query<
		(Entity, &Theme, Option<&mut ThemeTones>),
		Changed<Theme>,
	>,
) {
	for (entity, theme, tones) in themes.iter_mut() {
		let derived = ThemeTones::new(theme);
		match tones {
			Some(mut tones) => {
				tones.set_if_neq(derived);
			}
			None => {
				commands.entity(entity).insert(derived);
			}
		}
	}
}

/// Derive a [`Theme`]'s tones and write them into its layer the moment it is
/// inserted, a `<Theme>` patch included, so whatever reads them next, a
/// derivation or a bake, reads them current.
fn derive_on_insert(
	ev: On<Insert<Theme>>,
	mut themes: Query<(&Theme, &mut RuleSet, Option<&mut ThemeTones>)>,
	mut commands: Commands,
) -> Result {
	let (theme, mut rules, tones) = themes.get_mut(ev.entity)?;
	let derived = ThemeTones::new(theme);
	write_tones(&derived, &mut rules);
	match tones {
		Some(mut tones) => {
			tones.set_if_neq(derived);
		}
		None => {
			commands.entity(ev.entity).insert(derived);
		}
	}
	Ok(())
}

/// Rewrite the `:root` palette tones of each layer whose [`ThemeTones`]
/// changed since the last run.
fn rebuild_theme_tones(
	mut themes: Query<(&ThemeTones, &mut RuleSet), Changed<ThemeTones>>,
) {
	for (tones, mut rules) in themes.iter_mut() {
		write_tones(tones, &mut rules);
	}
}

/// Write `tones` into the `:root` default of `rules`.
///
/// The tones are the only color-dependent piece of a theme's `:root` default;
/// this writes their 707 tone declarations, every tone of every palette,
/// into the default rule, keyed by
/// token so it overwrites in place (idempotent — the
/// scheme/opacity/typography keys are untouched).
fn write_tones(tones: &ThemeTones, rules: &mut RuleSet) {
	rules
		.default_rule_mut()
		.push_declarations(Rule::new().with_extend(tones.declarations()));
}

#[cfg(feature = "css")]
pub(crate) fn default_token_map() -> CssTokenMap {
	CssTokenMap::default()
		.with_extend(ThemeTones::token_map())
		.with_extend(colors::token_map())
		.with_extend(geometry::token_map())
		.with_extend(motion::token_map())
		.with_extend(typography::token_map())
}

/// The Material component rules: the theme's own copy of the user agent's
/// [`non_visual_rule`] (so metadata/scripting tags resolve to
/// `display: none`), the component [`classes::all_rules`], the light/dark
/// scheme rules and how each draws the browser's own controls, and last its copy of the user agent's
/// [`hidden_attribute_rule`], an author rule ending the set so `hidden` wins
/// over a component class's `display`.
pub(crate) fn default_material_rules() -> Vec<Rule> {
	core::iter::once(non_visual_rule())
		.chain(classes::all_rules())
		.chain([
			themes::light_scheme(),
			themes::dark_scheme(),
			themes::native_controls(ColorScheme::Light),
			themes::native_controls(ColorScheme::Dark),
			hidden_attribute_rule(),
		])
		.collect()
}

/// The color-**independent** half of the `:root` default: the light scheme
/// token bindings, opacities, typography, geometry, and motion. These never
/// change with the seed color, so [`MaterialStylePlugin`] bakes them once and
/// lets [`rebuild_theme_tones`] own the color-dependent tones.
pub(crate) fn scheme_independent_declarations() -> Rule {
	Rule::new()
		.with_extend(themes::light_scheme())
		.with_extend(themes::default_opacities())
		.with_extend(typography::default_typography())
		.with_extend(geometry::default_shapes())
		.with_extend(geometry::default_elevations())
		.with_extend(motion::default_durations())
		.with_extend(motion::default_motions())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A user's patch to the entry's theme sets the one field it names
	/// in place, and the user's home's theme darkens a package never visited, each
	/// leaving the author's other fields be.
	#[cfg(all(feature = "scene", feature = "json"))]
	#[beet_core::test]
	async fn layers_lay_over_the_theme() {
		use crate::widgets::scene_editor::test_ext::*;
		use beet_net::prelude::*;
		use beet_scene::prelude::*;
		const MAIN: &str = r##"<main {Theme{color:"#9c1f4a", primary:"#006c4f"}}><p>hi</p></main>"##;
		let black = value!({
			"color": { "Srgba": { "red": 0.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 } }
		});
		let tables = || TableStore::new(InMemoryTableStore::new());
		let theme = |world: &mut World, root: Entity| {
			let main = world
				.get::<Activation>(root)
				.unwrap()
				.keys
				.world(EntityKey::ROOT)
				.unwrap();
			world.get::<Theme>(main).unwrap().clone()
		};
		let primary = Color::srgb_u8(0x00, 0x6c, 0x4f);
		let dark = Color::srgb(0.0, 0.0, 0.0);

		// the session's patch
		let (mut world, root) =
			entry_of(editor_world(), &[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		let patch = PatchRecord::parse(
			"main.bsx#0/org.beet.ui#theme",
			PatchOp::Set(black.clone()),
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				SceneLayers::put_patch(&world.entity(root), patch).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		let shown = theme(&mut world, root);
		shown.color.xpect_eq(dark);
		shown.primary.xpect_eq(Some(primary));

		// the user's home's, read in a package never visited
		let home = tables();
		let collection = Nsid::parse("org.beet.ui.theme").unwrap();
		Records::user(home.clone())
			.with_collection(collection.clone(), Owner::User)
			.put(&RecordId::named(collection, Rkey::SELF), black)
			.await
			.unwrap();
		let mut world = editor_world();
		world.global_mut().insert((home, HomeTableStore));
		let (mut world, root) = entry_of(world, &[("main.bsx", MAIN)]).await;
		settle(&mut world).await;
		let shown = theme(&mut world, root);
		shown.color.xpect_eq(dark);
		shown.primary.xpect_eq(Some(primary));
	}

	#[beet_core::test]
	fn material_rule_set() {
		MaterialStylePlugin::world()
			.with_state::<AncestorQuery<&RuleSet>, _>(|rules| {
				let rules = rules.global().unwrap();
				// OnPrimary lives in the scheme rules (and the light `:root`
				// default), so some rule resolves it
				rules.iter().any(|rule| {
					matches!(rule.get(&colors::OnPrimary.into()), Ok(Some(_)))
				})
			})
			.xpect_true();
	}

	/// The plugin installs the global palette, its tones derived at once, so
	/// a tree declaring no theme of its own resolves one.
	#[beet_core::test]
	fn installs_the_global_palette() {
		let world = MaterialStylePlugin.into_world();
		world
			.global()
			.get::<Theme>()
			.unwrap()
			.xpect_eq(Theme::default());
		world
			.global()
			.get::<ThemeTones>()
			.unwrap()
			.xpect_eq(ThemeTones::default());
	}

	/// The color a [`Theme`] derives for one palette tone, the expected value
	/// every assertion below compares a resolved role against.
	fn tone(theme: &Theme, key: impl Into<Token>) -> Color {
		Rule::new()
			.with_extend(ThemeTones::new(theme).declarations())
			.get_typed::<Color>(&key.into())
			.unwrap()
	}

	/// A theme seeded by color alone, the do-nothing shape every host gets.
	fn seeded(color: Color) -> Theme { Theme { color, ..default() } }

	/// A role resolves to its scheme's tone of this theme's palette, the same
	/// color the cascade resolves it to.
	#[beet_core::test]
	fn resolves_a_role_per_scheme() {
		let theme = seeded(Color::srgb(0.5, 0.0, 1.0));
		let theme_tones = ThemeTones::new(&theme);
		theme_tones
			.resolve(ColorScheme::Light, colors::OnPrimary)
			.unwrap()
			.xpect_eq(tone(&theme, tones::Primary100));
		theme_tones
			.resolve(ColorScheme::Dark, colors::OnPrimary)
			.unwrap()
			.xpect_eq(tone(&theme, tones::Primary20));
	}

	/// Inserting a [`Theme`] derives its [`ThemeTones`] at once, and rebuilding
	/// rewrites the `:root` palette tones to exactly that theme's, and a
	/// different seed yields different tones.
	#[beet_core::test]
	fn theme_recolors_root_tones() {
		let violet = seeded(Color::srgb(0.5, 0.0, 1.0));
		let mut world = MaterialStylePlugin::world();
		world.global_mut().insert(violet.clone());
		world.flush();
		world
			.global()
			.get::<ThemeTones>()
			.unwrap()
			.clone()
			.xpect_eq(ThemeTones::new(&violet));
		world.run_system_cached(rebuild_theme_tones).unwrap();

		world.with_state::<AncestorQuery<&RuleSet>, _>(|rules| {
			let rules = rules.global().unwrap();
			let root = rules.default_rule();
			// every tone the seed produces is resident in the `:root` default
			ThemeTones::new(&violet)
				.declarations()
				.iter()
				.all(|(key, _)| root.contains_key(key))
				.xpect_true();
			// a representative tone matches the seed's derived value ...
			root.get_typed::<Color>(&tones::Primary40.into())
				.unwrap()
				.xpect_eq(tone(&violet, tones::Primary40));
			// ... and differs from a different seed
			(tone(&violet, tones::Primary40)
				!= tone(&seeded(Color::srgb(1.0, 0.5, 0.0)), tones::Primary40))
			.xpect_true();
		});
	}

	/// An unset key derives from the seed, so a bare `<Theme color=../>` is
	/// unchanged by the split palette, and setting a key moves only that palette.
	#[beet_core::test]
	fn palette_keys_override_the_seed() {
		let seed = seeded(Color::srgb(0.0, 1.0, 0.75));
		let pink = Color::srgb_u8(0xf0, 0x28, 0xa8);
		let keyed = Theme {
			secondary: Some(pink),
			..seed.clone()
		};
		// the keyed palette moves off the seed-derived one ...
		(tone(&keyed, tones::Secondary40) != tone(&seed, tones::Secondary40))
			.xpect_true();
		// ... every other palette is untouched, still deriving from the seed.
		tone(&keyed, tones::Primary40).xpect_eq(tone(&seed, tones::Primary40));
		tone(&keyed, tones::Error40).xpect_eq(tone(&seed, tones::Error40));
		// a key holds its own hue, so tone 40 of the pink stays raspberry rather
		// than sliding purple: red dominates blue dominates green.
		let raspberry = tone(&keyed, tones::Secondary40).to_srgba();
		(raspberry.red > raspberry.blue && raspberry.blue > raspberry.green)
			.xpect_true();
	}

	/// The neutral key is split per mode: the light ramp is the cream, the dark
	/// ramp is the green-cast ink, and the inverse-surface roles cross over so an
	/// inverse surface renders as the other mode's surface.
	#[beet_core::test]
	fn split_neutral_ramps_per_mode() {
		let theme = Theme {
			neutral_light: Some(Color::srgb_u8(0xf4, 0xee, 0xde)),
			neutral_dark: Some(Color::srgb_u8(0x14, 0x21, 0x1d)),
			..seeded(Color::srgb(0.0, 1.0, 0.75))
		};
		// the light surface tone is warm (the cream leans red over blue) ...
		let cream = tone(&theme, tones::NeutralLight94).to_srgba();
		(cream.red > cream.blue).xpect_true();
		// ... and the dark one is green-cast (green over red, and dark).
		let ink = tone(&theme, tones::NeutralDark8).to_srgba();
		(ink.green > ink.red && ink.green < 0.2).xpect_true();
		// the two ramps genuinely differ at every shared tone
		(tone(&theme, tones::NeutralLight50)
			!= tone(&theme, tones::NeutralDark50))
		.xpect_true();
	}

	/// Each scheme's surface roles resolve through its OWN neutral ramp while the
	/// inverse-surface roles cross over to the other mode's, so a light page is
	/// cream with an ink inverse and a dark page is ink with a cream inverse.
	#[beet_core::test]
	fn schemes_resolve_their_own_neutral_ramp() {
		let theme = Theme {
			neutral_light: Some(Color::srgb_u8(0xf4, 0xee, 0xde)),
			neutral_dark: Some(Color::srgb_u8(0x14, 0x21, 0x1d)),
			..default()
		};
		let mut world = MaterialStylePlugin::world();
		world.global_mut().insert(theme.clone());
		world.run_system_cached(rebuild_theme_tones).unwrap();
		let light = world
			.spawn((rsx! { <div/> }, Classes::new([classes::LIGHT_SCHEME])))
			.id();
		let dark = world
			.spawn((rsx! { <div/> }, Classes::new([classes::DARK_SCHEME])))
			.id();

		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			// each scheme's surface is its own ramp's surface tone ...
			query
				.resolve(light, colors::Background, memo)
				.unwrap()
				.xpect_eq(tone(&theme, tones::NeutralLight94));
			query
				.resolve(dark, colors::Background, memo)
				.unwrap()
				.xpect_eq(tone(&theme, tones::NeutralDark8));
			// ... and each inverse surface crosses over to the other ramp.
			query
				.resolve(light, colors::InverseSurface, memo)
				.unwrap()
				.xpect_eq(tone(&theme, tones::NeutralDark20));
			query
				.resolve(dark, colors::InverseSurface, memo)
				.unwrap()
				.xpect_eq(tone(&theme, tones::NeutralLight90));
		});
	}
	/// The wordmark is one treatment worn at two scales: the poster class and the
	/// app bar title both resolve to the heaviest weight filled with the same
	/// primary the prose links use, and only the size tells them apart.
	#[beet_core::test]
	fn wordmark_treatment_at_both_scales() {
		let mut world = MaterialStylePlugin::world();
		let poster = world
			.spawn((rsx! { <div/> }, Classes::new([classes::TEXT_WORDMARK])))
			.id();
		let bar = world
			.spawn((rsx! { <a/> }, Classes::new(["app-bar-title"])))
			.id();
		let link = world.spawn(rsx! { <a/> }).id();

		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			let primary = query
				.resolve(link, style::properties::ForegroundColor, memo)
				.unwrap();
			for entity in [poster, bar] {
				query
					.resolve(entity, style::properties::FontWeightProp, memo)
					.unwrap()
					.xpect_eq(FontWeight::Absolute(900));
				query
					.resolve(entity, style::properties::ForegroundColor, memo)
					.unwrap()
					.xpect_eq(primary);
			}
			// the poster sets at display scale, the bar at title scale
			query
				.resolve(poster, style::properties::FontSize, memo)
				.unwrap()
				.xpect_eq(Length::Rem(3.5625));
			query
				.resolve(bar, style::properties::FontSize, memo)
				.unwrap()
				.xpect_eq(Length::Rem(1.375));
		});
	}

	#[beet_core::test]
	fn material_css() {
		MaterialStylePlugin::world()
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(query.global(), &default())
			})
			.xunwrap()
			.xpect_contains("--org-beet-ui-short2: 100ms;")
			.xpect_contains(
				"--org-beet-ui-headline-large-weight: var(--org-beet-ui-weight-bold);",
			);
	}

	/// The page/card surface fills are ungated, so the built CSS paints them on
	/// both targets: the charcell cascade (which skips `@media`-gated rules) reads
	/// the same `.page`/`.card-filled` backgrounds as the web. The page sits on the
	/// conservative `Background` role, the card on a distinct surface tone.
	#[beet_core::test]
	fn surface_fills_paint_on_both_targets() {
		let builder = CssBuilder::default()
			.with_format_variables(FormatVariables::short());
		MaterialStylePlugin::world()
			.with_state::<StyleQuery, _>(|query| {
				query.build_css(query.global(), &builder)
			})
			.xunwrap()
			.xpect_contains(".page")
			.xpect_contains("var(--background)")
			.xpect_contains(".card-filled")
			.xpect_contains("var(--surface-container-highest)");
	}

	/// A deep `.card-filled` under a `.dark-scheme` ancestor resolves the card
	/// surface tone (`SurfaceContainerHighest`, which the web fill points at) to
	/// the dark value, not the light `:root` fallback — the "white card on a dark
	/// page" bug. Asserted on the token rather than the now-web-only background
	/// property, so it holds on both targets.
	#[beet_core::test]
	fn nested_card_inherits_dark_scheme() {
		let mut world = MaterialStylePlugin::world();
		let body = world
			.spawn((rsx! { <div/> }, Classes::new([classes::DARK_SCHEME])))
			.id();
		let mid = world.spawn((rsx! { <main/> }, ChildOf(body))).id();
		let card = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::CARD_FILLED]),
				ChildOf(mid),
			))
			.id();
		// a bare element with no scheme ancestor falls back to the light `:root`.
		let bare = world.spawn(rsx! { <div/> }).id();
		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			let card_tone = query
				.resolve(card, colors::SurfaceContainerHighest, memo)
				.unwrap();
			// the nested card inherits the dark ancestor's tone ...
			card_tone.xpect_eq(
				query
					.resolve(body, colors::SurfaceContainerHighest, memo)
					.unwrap(),
			);
			// ... not the light `:root` fallback a bare element resolves.
			(card_tone
				!= query
					.resolve(bare, colors::SurfaceContainerHighest, memo)
					.unwrap())
			.xpect_true();
		});
	}

	/// Content transcluded into a `.dark-scheme` layout by [`Portal`] (no
	/// `ChildOf` edge) still inherits the layout's scheme through the holder, so a
	/// card in referenced content resolves the dark surface tone, not the light
	/// `:root` fallback. This is the document-layout transclusion path that
	/// produced the "white card". Asserted on the surface token (the web fill
	/// points at it) rather than the now-web-only background property.
	#[beet_core::test]
	fn render_ref_content_inherits_dark_scheme() {
		let mut world = MaterialStylePlugin::world();
		// content is its own root (no ChildOf to the layout), holding a card
		let content = world.spawn(rsx! { <main/> }).id();
		let card = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::CARD_FILLED]),
				ChildOf(content),
			))
			.id();
		// layout body carries the scheme; a holder transcludes the content by ref
		let body = world
			.spawn((rsx! { <div/> }, Classes::new([classes::DARK_SCHEME])))
			.id();
		world.spawn((Portal::new(content), ChildOf(body)));
		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			let card_tone = query
				.resolve(card, colors::SurfaceContainerHighest, memo)
				.unwrap();
			let dark_highest = query
				.resolve(body, colors::SurfaceContainerHighest, memo)
				.unwrap();
			card_tone.xpect_eq(dark_highest);
		});
	}

	/// A scheme-gated rule applies where the element's nearest scheme class
	/// is its scheme, so a region pinned to the other scheme inside it is
	/// left out, and nowhere in a tree carrying no scheme.
	#[beet_core::test]
	fn scheme_gate_follows_the_nearest_scheme() {
		let mut world = MaterialStylePlugin::world();
		world.global_mut().get_or_init::<RuleSet>().insert_rule(
			Rule::class("probe")
				.with_scheme(ColorScheme::Dark)
				.with_value(style::properties::FontSize, Length::Rem(3.)),
		);
		let probe = |world: &mut World, parent: Option<Entity>| {
			let mut entity =
				world.spawn((rsx! { <span/> }, Classes::new(["probe"])));
			if let Some(parent) = parent {
				entity.insert(ChildOf(parent));
			}
			entity.id()
		};
		let dark = world
			.spawn((rsx! { <div/> }, Classes::new([classes::DARK_SCHEME])))
			.id();
		let in_dark = probe(&mut world, Some(dark));
		let light = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::LIGHT_SCHEME]),
				ChildOf(dark),
			))
			.id();
		let in_light = probe(&mut world, Some(light));
		let bare = probe(&mut world, None);
		world.with_state::<RuleSetQuery, _>(|query| {
			let size = |entity| {
				query.resolve(
					entity,
					style::properties::FontSize,
					&mut default(),
				)
			};
			size(in_dark).xpect_eq(Some(Length::Rem(3.)));
			(size(in_light) != Some(Length::Rem(3.))).xpect_true();
			(size(bare) != Some(Length::Rem(3.))).xpect_true();
		});
	}

	/// The web form of a scheme gate scopes the rule to its scheme's class,
	/// stopping at the other's.
	#[beet_core::test]
	fn scheme_gate_serializes_as_a_scope() {
		CssBuilder::default()
			.build(
				&default_token_map()
					.with_extend(crate::style::properties::token_map()),
				&RuleSet::new(Rule::new()).with_rules(vec![
					Rule::class("probe")
						.with_scheme(ColorScheme::Light)
						.with_value(
							style::properties::DisplayProp,
							Display::None,
						),
				]),
			)
			.unwrap()
			.xpect_contains("@scope (.light-scheme) to (.dark-scheme)")
			.xpect_contains(".probe");
	}

	/// A descendant with no scheme class of its own inherits the nearest
	/// ancestor's scheme through the cascade, overriding the light `:root`
	/// default.
	#[beet_core::test]
	fn descendant_inherits_scheme_class() {
		let mut world = MaterialStylePlugin::world();
		let parent = world
			.spawn((rsx! { <div/> }, Classes::new([classes::DARK_SCHEME])))
			.id();
		let child = world.spawn((rsx! { <span/> }, ChildOf(parent))).id();
		// a sibling with no scheme falls back to the light `:root` default
		let bare = world.spawn(rsx! { <span/> }).id();

		world.with_state::<RuleSetQuery, _>(|query| {
			let memo = &mut default();
			let child_surface =
				query.resolve(child, colors::Surface, memo).unwrap();
			// inherits the parent's dark scheme ...
			child_surface.xpect_eq(
				query.resolve(parent, colors::Surface, memo).unwrap(),
			);
			// ... which differs from the do-nothing light fallback
			(child_surface
				!= query.resolve(bare, colors::Surface, memo).unwrap())
			.xpect_true();
		});
	}

	/// End-to-end: a `.page` root carrying a scheme class resolves the scheme's
	/// `Background` base and foreground on the charcell cascade too (the fill is
	/// ungated, so the terminal paints it), and the light and dark schemes resolve
	/// to different tones.
	#[beet_core::test]
	fn scheme_class_themes_page() {
		// `RealtimeParsePlugin` wires `PostParseTree` into the main loop so
		// `update_local` resolves styles (the on-demand render paths run it directly)
		let mut world = (
			MaterialStylePlugin::default(),
			StylePlugin,
			RealtimeParsePlugin,
		)
			.into_world();
		let light = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::PAGE, classes::LIGHT_SCHEME]),
				FlexBuffer::new(40),
			))
			.id();
		let dark = world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::PAGE, classes::DARK_SCHEME]),
				FlexBuffer::new(40),
			))
			.id();

		world.update_local();
		let light_style =
			world.entity(light).get::<VisualStyle>().unwrap().clone();
		let dark_style =
			world.entity(dark).get::<VisualStyle>().unwrap().clone();

		// the scheme themes the page foreground, differing between schemes ...
		light_style.foreground.is_some().xpect_true();
		(light_style.foreground != dark_style.foreground).xpect_true();
		// ... and the ungated `Background` fill paints on charcell too, its tone
		// differing between schemes.
		light_style.background.is_some().xpect_true();
		(light_style.background != dark_style.background).xpect_true();
	}

	/// A theme's `Primary40` as the css bake writes it.
	fn css_tone(theme: &Theme) -> String {
		tone(theme, tones::Primary40)
			.as_css_value()
			.unwrap()
			.to_string()
	}

	/// Two subtrees of one world, each declaring its own theme, resolve and
	/// bake their own tones, on the terminal through the cascade and on the
	/// web through their stylesheet, and a subtree declaring none the global one.
	#[beet_core::test]
	fn themes_scope_by_ancestry() {
		let violet = seeded(Color::srgb(0.5, 0.0, 1.0));
		let orange = seeded(Color::srgb(1.0, 0.5, 0.0));
		let mut world = MaterialStylePlugin::world();
		world.global_mut().get_or_init::<RuleSet>().insert_rule(
			Rule::tag("p")
				.with_token(
					style::properties::ForegroundColor,
					tones::Primary40,
				)
				.unwrap(),
		);
		// a `<section>` carrying `theme`, and the `<p>` it holds
		let section = |world: &mut World, theme: Option<Theme>| {
			let mut section = world.spawn(rsx! { <section><p/></section> });
			if let Some(theme) = theme {
				section.insert(theme);
			}
			let section = section.id();
			world.flush();
			let para = world.entity(section).get::<Children>().unwrap()[0];
			(section, para)
		};
		let scopes = [
			(section(&mut world, Some(violet.clone())), violet),
			(section(&mut world, Some(orange.clone())), orange),
			(section(&mut world, None), Theme::default()),
		];
		let builder = CssBuilder::default();
		for ((section, para), theme) in scopes {
			// the terminal: the cascade the charcell paint reads
			world
				.with_state::<RuleSetQuery, _>(|query| {
					query
						.resolve(
							para,
							style::properties::ForegroundColor,
							&mut default(),
						)
						.unwrap()
				})
				.xpect_eq(tone(&theme, tones::Primary40));
			// the web: the stylesheet a page under the subtree bakes
			world
				.with_state::<StyleQuery, _>(|query| {
					query.build_css(section, &builder)
				})
				.unwrap()
				.xpect_contains(css_tone(&theme));
		}
	}

	/// A theme changed in place recolors its own subtree at the next
	/// schedule, leaving the global tones alone.
	#[beet_core::test]
	fn a_scoped_theme_changes_in_place() {
		let mut app = App::new();
		app.add_plugins((StylePlugin, MaterialStylePlugin));
		let world = app.world_mut();
		let scoped = world.spawn(seeded(Color::srgb(0.5, 0.0, 1.0))).id();
		world.flush();
		let orange = seeded(Color::srgb(1.0, 0.5, 0.0));
		*world.get_mut::<Theme>(scoped).unwrap() = orange.clone();
		app.update();
		let world = app.world();
		world
			.get::<RuleSet>(scoped)
			.unwrap()
			.default_rule()
			.get_typed::<Color>(&tones::Primary40.into())
			.unwrap()
			.xpect_eq(tone(&orange, tones::Primary40));
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.default_rule()
			.get_typed::<Color>(&tones::Primary40.into())
			.unwrap()
			.xpect_eq(tone(&Theme::default(), tones::Primary40));
	}
}
