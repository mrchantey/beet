//! [`ThemeTones`]: every tone of the palettes a [`Theme`] seeds, the one place
//! they are computed.
//!
//! The color maths runs once per theme, as the theme lands, into the
//! [`ThemeTones`] beside it, and everything drawing in the brand colors reads
//! them from its scope rather than recomputing: the `:root` tone declarations
//! the css bake and the charcell cascade resolve, a role resolved outside the
//! cascade ([`ThemeTones::resolve`]: a browser tint, a social card, a
//! syndicated record) and a drawing's script (a logo drawn in the brand, a
//! `ScriptPicture`'s or a derived file's), which names the tones as its
//! input.
#![cfg_attr(rustfmt, rustfmt_skip)]
use crate::prelude::*;
use crate::style::Paint;
use crate::style::CssVariable;
use crate::style::material::themes;
use crate::style::material::themes::MaterialColorExt;
use crate::style::material::tones;
#[cfg(feature = "css")]
use crate::style::AsCssRule;
#[cfg(feature = "css")]
use crate::style::CssRule;
#[cfg(feature = "css")]
use crate::style::CssTokenMap;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;
use heck::ToLowerCamelCase;
use heck::ToUpperCamelCase;
use material_colors::palette::CorePalette;
use material_colors::palette::TonalPalette;
use serde::Serialize;

/// One Material palette a [`Theme`] key seeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemePalette {
	/// Seeded by [`Theme::primary`].
	Primary,
	/// Seeded by [`Theme::secondary`].
	Secondary,
	/// Seeded by [`Theme::tertiary`].
	Tertiary,
	/// Seeded by [`Theme::neutral_light`].
	NeutralLight,
	/// Seeded by [`Theme::neutral_dark`].
	NeutralDark,
	/// Seeded by [`Theme::neutral_variant`].
	NeutralVariant,
	/// Seeded by [`Theme::error`].
	Error,
}

impl ThemePalette {
	/// The palette's name, that of the [`Theme`] field keying it, ie
	/// `neutral_light`, so a script reads a stored theme and its tones by one
	/// vocabulary.
	pub fn name(&self) -> &'static str {
		match self {
			Self::Primary => "primary",
			Self::Secondary => "secondary",
			Self::Tertiary => "tertiary",
			Self::NeutralLight => "neutral_light",
			Self::NeutralDark => "neutral_dark",
			Self::NeutralVariant => "neutral_variant",
			Self::Error => "error",
		}
	}

	/// The palette `name` names, ie `neutral_light`, or in a css variable's
	/// spelling `neutral-light`.
	pub fn from_name(name: &str) -> Option<Self> {
		Self::ALL
			.into_iter()
			.find(|palette| palette.name().replace('_', "-") == name.replace('_', "-"))
	}

	/// The palette's name in a tone token's name, ie `NeutralLight` of
	/// `$token:NeutralLight8`.
	pub fn token_name(&self) -> String { self.name().to_upper_camel_case() }

	/// Every palette, in the order a [`Theme`] declares its keys.
	pub const ALL: [Self; 7] = [
		Self::Primary,
		Self::Secondary,
		Self::Tertiary,
		Self::NeutralLight,
		Self::NeutralDark,
		Self::NeutralVariant,
		Self::Error,
	];
}

/// Every tone 0 to 100 of the seven tonal palettes a [`Theme`] seeds, with
/// each palette's key color, kept current beside it by
/// [`MaterialStylePlugin`](crate::style::material::MaterialStylePlugin) as
/// the theme changes, and so scoped as the theme is: read through
/// `AncestorQuery<&ThemeTones>` from the entity that asks.
///
/// Each key color holds its own hue and chroma across its ramp, and an unset
/// key falls back to the seed-derived [`CorePalette`], so a bare
/// `<Theme color=../>` generates exactly the Material palette the seed always
/// produced. The neutral key is split per mode: [`Theme::neutral_light`] seeds
/// the light scheme's surfaces and the dark scheme's inverse surfaces, and
/// [`Theme::neutral_dark`] the reverse.
///
/// Serializes as an object of hex ramps keyed by [`ThemePalette::name`] in
/// [`ThemePalette::ALL`] order, so a script reads `tones.neutral_light[94]`,
/// and the same theme serializes to the same bytes, so a derived file may name
/// the tones as an input, read from its own scope.
///
/// A typed record, `org.beet.ui#themeTones`, so each tone is a field
/// (`neutral_light.[94]`) and its css variable the name that address gives it
/// ([`Self::variable`]).
#[derive(Debug, Clone, PartialEq, Component, Reflect, LexiconDef)]
#[reflect(opaque)]
#[reflect(Component, Default, Serialize, Derived, LexiconDef)]
pub struct ThemeTones(Vec<(ThemePalette, ThemeRamp)>);

/// One palette's key color and its every tone.
#[derive(Debug, Clone, PartialEq)]
struct ThemeRamp {
	key: Color,
	/// Tones 0 to 100, black to white.
	tones: Vec<Color>,
}

impl Default for ThemeTones {
	fn default() -> Self { Self::new(&Theme::default()) }
}

impl ThemeTones {
	/// The tones `entity` resolves by ancestry, for code holding a `&World`.
	///
	/// ## Errors
	/// Errors when nothing in its lineage, the global entity included, carries
	/// them, ie a world without
	/// [`MaterialStylePlugin`](crate::style::material::MaterialStylePlugin).
	pub fn of(world: &World, entity: Entity) -> Result<&Self> {
		AncestorQuery::world_get::<Self>(world, entity).ok_or_else(|| {
			bevyhow!(
				"no theme applies to {entity}: `MaterialStylePlugin` installs the global one"
			)
		})
	}

	/// The tones `theme` seeds.
	pub fn new(theme: &Theme) -> Self {
		let core = CorePalette::of(theme.color.to_argb());
		// a key color holds its own hue and chroma, rather than being pushed
		// through a Material variant, so a low-chroma key (the cream, a tinted
		// ink) keeps the cast it was picked for.
		let seeded = |palette: ThemePalette| -> (Option<Color>, &TonalPalette) {
			match palette {
				ThemePalette::Primary => (theme.primary, &core.primary),
				ThemePalette::Secondary => (theme.secondary, &core.secondary),
				ThemePalette::Tertiary => (theme.tertiary, &core.tertiary),
				ThemePalette::NeutralLight => (theme.neutral_light, &core.neutral),
				ThemePalette::NeutralDark => (theme.neutral_dark, &core.neutral),
				ThemePalette::NeutralVariant => (theme.neutral_variant, &core.neutral_variant),
				ThemePalette::Error => (theme.error, &core.error),
			}
		};
		Self(
			ThemePalette::ALL
				.into_iter()
				.map(|palette| {
					let ramp = match seeded(palette) {
						(Some(key), _) => TonalPalette::from_hct(key.to_argb().into()),
						(None, seeded) => seeded.clone(),
					};
					(palette, ThemeRamp {
						key: Color::from_argb(ramp.key_color().into()),
						tones: (0..=100).map(|tone| Color::from_argb(ramp.tone(tone))).collect(),
					})
				})
				.collect(),
		)
	}

	/// The color of `palette` at `tone`, 0 black to 100 white.
	pub fn tone(&self, palette: ThemePalette, tone: u8) -> Color {
		self.ramp(palette).tones[tone.min(100) as usize]
	}

	/// The css variable of `palette` at `tone`, the name its field's address
	/// gives it, ie `--org-beet-ui-themeTones-primary-40`.
	pub fn variable(palette: ThemePalette, tone: u8) -> CssVariable {
		CssVariable::of_field::<Self>(&format!("{}.[{tone}]", palette.name()))
	}

	/// `text` with each tone's `var(<variable>, <fallback>)`, and each
	/// `color-mix(..)` of them, written as hex, ie an svg drawn in variable
	/// fills for a target that reads no css variable (a raster). A variable
	/// naming no palette tone takes its fallback, as css would where none is
	/// declared ([`Paint::resolve_text`]).
	pub fn resolve_variables(&self, text: &str) -> String {
		Paint::resolve_text(text, &|name| self.variable_color(name))
	}

	/// The tone the css variable `name` holds, ie
	/// `--org-beet-ui-themeTones-primary-40`, `None` for a name naming no
	/// palette tone.
	pub(crate) fn variable_color(&self, name: &str) -> Option<Srgba> {
		// every tone's variable is the record's name, a palette and a tone
		let (palette, tone) = name
			.strip_prefix(&CssVariable::of_field::<Self>("").to_string())?
			.strip_prefix('-')?
			.rsplit_once('-')?;
		self.tone(ThemePalette::from_name(palette)?, tone.parse().ok()?)
			.to_srgba()
			.xsome()
	}

	/// The css declaring each tone these change from `base` over a sheet
	/// already baked in it, `None` where they change none.
	pub fn css_over(&self, base: &Self) -> Option<String> {
		let declarations = Self::tokens()
			.iter()
			.filter(|(palette, tone, _)| {
				self.tone(*palette, *tone) != base.tone(*palette, *tone)
			})
			.map(|(palette, tone, _)| {
				format!(
					"{}:{};",
					Self::variable(*palette, *tone),
					self.tone(*palette, *tone).to_srgba().to_hex()
				)
			})
			.collect::<String>();
		(!declarations.is_empty()).then(|| format!(":root{{{declarations}}}"))
	}

	/// The key color seeding `palette`: the theme's own where it sets one,
	/// else the one the seed derived.
	pub fn key(&self, palette: ThemePalette) -> Color { self.ramp(palette).key }

	fn ramp(&self, palette: ThemePalette) -> &ThemeRamp {
		self.0
			.iter()
			.find(|(held, _)| *held == palette)
			.map(|(_, ramp)| ramp)
			.expect("tones hold every palette")
	}

	/// The color `role` takes in `scheme`, ie [`colors::Background`] of the
	/// light scheme: the scheme's tone for that role, read exactly as the
	/// cascade reads it.
	///
	/// For a consumer outside the cascade, ie a syndicated record naming the
	/// site's colors, which has no element to resolve against.
	///
	/// # Errors
	/// Errors when `role` is not a color role of the scheme.
	///
	/// [`colors::Background`]: crate::style::material::colors::Background
	pub fn resolve(&self, scheme: ColorScheme, role: impl Into<Token>) -> Result<Color> {
		let roles = match scheme {
			ColorScheme::Light => themes::light_scheme(),
			ColorScheme::Dark => themes::dark_scheme(),
		};
		let role = role.into();
		match roles.get(&role)? {
			Some(TokenValue::Token(tone)) => Self::tone_of(tone.key())
				.map(|(palette, tone)| self.tone(palette, tone))
				.ok_or_else(|| bevyhow!("`{tone}` is no palette tone")),
			Some(TokenValue::Value(value)) => value.into_typed::<Color>(),
			None => bevybail!("`{role}` is not a color role of the scheme"),
		}
	}

	/// The `:root` tone declarations: every tone of every palette
	/// ([`Self::tokens`]), so the terminal and a raster resolve any, while a
	/// web sheet declares those it reads ([`Self::token_map`]).
	pub(crate) fn declarations(&self) -> Vec<(TokenKey, TokenValue)> {
		Self::tokens()
			.iter()
			.map(|(palette, tone, token)| {
				(
					token.key().clone(),
					TypedValue::new(self.tone(*palette, *tone))
						.expect("a color serializes")
						.into(),
				)
			})
			.collect()
	}

	/// The token of `palette` at `tone`, named `Primary24` and keyed
	/// `org.beet.ui#primary24` as the consts of [`tones`] are, so
	/// `Self::token(ThemePalette::Primary, 40)` is [`tones::Primary40`].
	///
	/// # Panics
	/// Panics for a tone past 100.
	pub fn token(palette: ThemePalette, tone: u8) -> Token {
		assert!(tone <= 100, "tone {tone} is past 100");
		// `tokens` holds each palette's 101 tones in `ThemePalette::ALL` order
		let palette = ThemePalette::ALL
			.iter()
			.position(|held| *held == palette)
			.expect("every palette is in `ALL`");
		Self::tokens()[palette * 101 + tone as usize].2.clone()
	}

	/// Every tone 0 to 100 of each palette, with its palette, tone and token,
	/// built once.
	pub fn tokens() -> &'static [(ThemePalette, u8, Token)] {
		static TOKENS: LazyLock<Vec<(ThemePalette, u8, Token)>> = LazyLock::new(|| {
			// the lexicon the consts of `tones` are keyed under
			let lexicon = DefId::of::<tones::Primary0>().lexicon();
			ThemePalette::ALL
				.into_iter()
				.flat_map(|palette| (0..=100).map(move |tone| (palette, tone)))
				.map(|(palette, tone)| {
					let name = format!("{}{tone}", palette.name().to_lower_camel_case());
					let key = lexicon.def(&name).expect("a tone names a def");
					(palette, tone, Token::new(TokenKey::new(key), ValueSchema::type_ref::<Color>()))
				})
				.collect()
		});
		&TOKENS
	}

	/// The tone token `name` names, ie `Primary24` or `NeutralLight8`, `None`
	/// for a name naming no palette and tone.
	///
	/// # Errors
	/// Errors for a palette's tone past 100, ie `Primary101`.
	pub fn parse_token(name: &str) -> Option<Result<Token>> {
		let (palette, tone) = ThemePalette::ALL.into_iter().find_map(|palette| {
			name.strip_prefix(&palette.token_name())
				.filter(|tone| !tone.is_empty() && tone.chars().all(|ch| ch.is_ascii_digit()))
				.map(|tone| (palette, tone))
		})?;
		match tone.parse::<u8>().ok().filter(|tone| *tone <= 100) {
			Some(tone) => Self::token(palette, tone).xok(),
			None => Err(bevyhow!(
				"`{name}` names tone {tone} of {}: a palette's tones are 0 to 100",
				palette.name()
			)),
		}
		.xsome()
	}

	/// The palette and tone the token keyed `key` holds, `None` for a key of
	/// no tone.
	pub fn tone_of(key: &TokenKey) -> Option<(ThemePalette, u8)> {
		static BY_KEY: LazyLock<HashMap<TokenKey, (ThemePalette, u8)>> = LazyLock::new(|| {
			ThemeTones::tokens()
				.iter()
				.map(|(palette, tone, token)| (token.key().clone(), (*palette, *tone)))
				.collect()
		});
		BY_KEY.get(key).copied()
	}

	/// The name the tone token keyed `key` is bound by, ie `Primary24`,
	/// `None` for a key of no tone.
	pub fn name_of(key: &TokenKey) -> Option<String> {
		Self::tone_of(key).map(|(palette, tone)| format!("{}{tone}", palette.token_name()))
	}

	/// The tones a web sheet always declares, the consts of [`tones`], with
	/// the palette and tone each holds: a palette's every tenth tone with 95
	/// and 99, and the neutrals' 8 and 94 the surfaces read.
	pub fn fixed_tokens() -> Vec<(ThemePalette, u8, Token)> {
		Self::tokens()
			.iter()
			.filter(|(palette, tone, _)| Self::is_fixed(*palette, *tone))
			.cloned()
			.collect()
	}

	/// Whether every sheet declares `palette`'s `tone`.
	fn is_fixed(palette: ThemePalette, tone: u8) -> bool {
		use ThemePalette::*;
		match tone {
			8 | 94 => matches!(palette, NeutralLight | NeutralDark),
			95 | 99 => true,
			tone => tone % 10 == 0,
		}
	}


	/// The css of every tone: each its field's variable
	/// ([`Self::variable`]), the [fixed](Self::fixed_tokens) ones declared in
	/// every sheet and every other only where the sheet reads it.
	#[cfg(feature = "css")]
	pub(crate) fn token_map() -> CssTokenMap {
		let fixed = Self::fixed_tokens()
			.into_iter()
			.map(|(_, _, token)| token.key().clone())
			.collect::<HashSet<_>>();
		Self::tokens()
			.iter()
			.fold(CssTokenMap::default(), |map, (palette, tone, token)| {
				map.insert_keyed(token.key().clone(), ToneCss {
					key: token.key().clone(),
					variable: Self::variable(*palette, *tone),
					on_demand: !fixed.contains(token.key()),
				})
			})
	}
}

/// The css of one palette tone, its field's variable.
#[cfg(feature = "css")]
struct ToneCss {
	key: TokenKey,
	variable: CssVariable,
	on_demand: bool,
}

#[cfg(feature = "css")]
impl AsCssRule for ToneCss {
	fn as_css_rule(&self, value: &TokenValue) -> Result<CssRule> {
		CssRule::from_key_value::<Color>(&self.key, value)
	}
	fn fixed_name(&self) -> Option<CssVariable> { Some(self.variable.clone()) }
	fn on_demand(&self) -> bool { self.on_demand }
}

impl Serialize for ThemeTones {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		use serde::ser::SerializeMap;
		let mut map = serializer.serialize_map(Some(self.0.len()))?;
		for (palette, ramp) in &self.0 {
			let hex = ramp.tones.iter().map(|tone| tone.to_srgba().to_hex()).collect::<Vec<_>>();
			map.serialize_entry(palette.name(), &hex)?;
		}
		map.end()
	}
}

#[cfg(test)]
mod test {
	use crate::style::material::*;
	use crate::style::*;
	use beet_core::prelude::*;

	/// The name each fixed tone takes in the global sheet of `world` that
	/// `format` bakes, in [`ThemeTones::fixed_tokens`] order.
	fn tone_names(world: &mut World, format: FormatVariables) -> Vec<String> {
		let names = world
			.with_state::<StyleQuery, _>(|query| {
				query.variable_names(
					query.global(),
					&CssBuilder::default().with_format_variables(format),
				)
			})
			.unwrap();
		ThemeTones::fixed_tokens()
			.into_iter()
			.map(|(_, _, token)| {
				names[&CssVariable::from_token_key(token.key())].to_string()
			})
			.collect()
	}

	/// Every tone variable is its field's address in every build, the record's
	/// registered NSID, the palette and the tone, every separator a hyphen.
	#[beet_core::test]
	fn tone_names_are_addressed() {
		let mut world = MaterialStylePlugin::world();
		let full = tone_names(&mut world, FormatVariables::Full);
		tone_names(&mut world, FormatVariables::short()).xpect_eq(full.clone());
		tone_names(&mut world, FormatVariables::Hash { min_len: 4 }).xpect_eq(full.clone());
		let nsid = world
			.resource::<AppTypeRegistry>()
			.read()
			.xmap(|registry| {
				ReflectLexiconDef::def_of(&registry, core::any::TypeId::of::<ThemeTones>())
			})
			.unwrap();
		ThemeTones::fixed_tokens()
			.into_iter()
			.map(|(palette, tone, _)| {
				format!("--{}-{}-{tone}", nsid.as_str().replace(['.', '#'], "-"), palette.name())
			})
			.collect::<Vec<_>>()
			.xpect_eq(full.clone());
		full.join("\n").xpect_snapshot();
	}

	/// Each tone variable resolves to its tone, a stranger to its fallback.
	#[beet_core::test]
	fn resolves_tone_variables() {
		let tones = ThemeTones::default();
		let hex = |palette, tone| tones.tone(palette, tone).to_srgba().to_hex();
		tones
			.resolve_variables("a:var(--org-beet-ui-themeTones-primary-43,#000); b:var(--org-beet-ui-themeTones-neutral_light-94, #111); c:var(--org-beet-ui-themeTones-sky-4,#222) d")
			.xpect_eq(format!(
				"a:{}; b:{}; c:#222222 d",
				hex(ThemePalette::Primary, 43),
				hex(ThemePalette::NeutralLight, 94)
			));
	}

	/// The site's brand keys sit at their palettes' anchor tones, which a
	/// script drawing in them relies on.
	#[beet_core::test]
	fn reads_a_tone() {
		let theme = Theme {
			primary: Some(Color::srgb_u8(0x00, 0x6c, 0x4f)),
			neutral_light: Some(Color::srgb_u8(0xf4, 0xee, 0xde)),
			..default()
		};
		let tones = Value::from_serde(ThemeTones::new(&theme)).unwrap();
		tones["primary"][40].as_str().unwrap().xpect_eq("#006C4F");
		tones["neutral_light"][94].as_str().unwrap().xpect_eq("#F4EEDE");
		tones["error"].as_list().unwrap().len().xpect_eq(101);
	}
}
