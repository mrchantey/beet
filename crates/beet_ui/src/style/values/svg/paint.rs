//! [`Paint`]: what a shape is filled or stroked with.
use crate::prelude::*;
use crate::style::AsCssValue;
use crate::style::CssValue;
use crate::style::CssVariable;
use crate::style::material::DesignTokens;
use beet_core::prelude::*;
use bevy::math::StableInterpolate;

/// What a shape is filled or stroked with, the value of the `fill` and
/// `stroke` properties.
///
/// A design token ([`Self::Token`]) follows the theme in scope, so an author
/// never spells a css variable: the sheet names each one. Colors mix in sRGB,
/// as both SMIL and css `color-mix(in srgb, ..)` do. A token's color is
/// unknown until it is shown, so halfway to or from one is a [`Self::Mix`] of
/// the two, which the web writes as a `color-mix` following a live theme.
///
/// Its text is css's, a token written `$token:Name` as markup binds one:
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_ui::style::*;
/// # use beet_core::prelude::*;
/// # use bevy::math::StableInterpolate;
/// let paint = |text| Paint::parse(text).unwrap();
/// paint("#000000")
/// 	.interpolate_stable(&paint("#FFFFFF"), 0.2)
/// 	.to_string()
/// 	.xpect_eq("#333333");
/// paint("$token:Primary")
/// 	.interpolate_stable(&paint("$token:Secondary"), 0.25)
/// 	.to_string()
/// 	.xpect_eq("color-mix(in srgb, $token:Primary, $token:Secondary 25%)");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub enum Paint {
	/// Nothing is painted.
	#[default]
	None,
	/// One color, its text the nearest of 255 levels in each channel.
	Color(Srgba),
	/// The color a design token resolves to where this is shown, ie
	/// `$token:Primary`.
	Token(Token),
	/// The color a css variable holds where this is shown, as markup that
	/// already spells one writes it, ie a raw svg's `fill="var(--leaf)"`.
	Variable {
		/// The variable's name, its leading `--` included.
		name: SmolStr,
		/// What is painted where the variable is not set.
		fallback: Option<Box<Paint>>,
	},
	/// Part way from one paint to another.
	Mix {
		/// The paint at no share.
		from: Box<Paint>,
		/// The paint at a whole share.
		to: Box<Paint>,
		/// The share of `to`, zero to one.
		share: Fraction,
	},
}

impl Paint {
	/// What a design token's text begins with, `$token:Primary`.
	pub const TOKEN_PREFIX: &str = DataLiteral::TOKEN_PREFIX;

	/// The paint `text` writes: `none`, a hex color, `rgb(..)`, a design
	/// token `$token:Name`, `var(..)` or `color-mix(in srgb, ..)`.
	///
	/// # Errors
	/// Errors naming `text` where it is none of them.
	pub fn parse(text: &str) -> Result<Self> {
		Self::read(text.trim()).ok_or_else(|| {
			bevyhow!(
				"`{text}` is no paint, ie `none`, `#006C4F`, `$token:Primary` \
				 or `color-mix(in srgb, #006C4F, $token:Primary 25%)`"
			)
		})
	}

	/// This paint with every token and variable replaced by the color
	/// `token` or `variable` answers for it, a variable's fallback where it
	/// answers none, and every mix of two colors mixed, so a renderer
	/// reading no css can paint it. `None` where one resolves to nothing.
	///
	/// ```
	/// # use beet_ui::style::*;
	/// # use beet_core::prelude::*;
	/// let leaf = |name: &str| (name == "--leaf").then(|| Srgba::hex("#006C4F").unwrap());
	/// Paint::parse("color-mix(in srgb, var(--leaf), var(--root, #FFFFFF) 50%)")
	/// 	.unwrap()
	/// 	.resolve(&|_| None, &leaf)
	/// 	.unwrap()
	/// 	.to_string()
	/// 	.xpect_eq("#80B6A7");
	/// Paint::parse("var(--root)").unwrap().resolve(&|_| None, &leaf).xpect_none();
	/// ```
	pub fn resolve(
		&self,
		token: &impl Fn(&Token) -> Option<Srgba>,
		variable: &impl Fn(&str) -> Option<Srgba>,
	) -> Option<Self> {
		match self {
			Self::None | Self::Color(_) => Some(self.clone()),
			Self::Token(held) => token(held).map(Self::Color),
			Self::Variable { name, fallback } => variable(name)
				.map(Self::Color)
				.or_else(|| fallback.as_ref()?.resolve(token, variable)),
			Self::Mix { from, to, share } => from
				.resolve(token, variable)?
				.interpolate_stable(&to.resolve(token, variable)?, **share)
				.xsome(),
		}
	}

	/// `text` with each `var(..)` and `color-mix(..)` in it written as the
	/// color it [resolves](Self::resolve) to, ie an svg drawn in variable
	/// fills for a raster, which reads no css. One that resolves to nothing
	/// is left as it is.
	///
	/// ```
	/// # use beet_ui::style::*;
	/// # use beet_core::prelude::*;
	/// let leaf = |name: &str| (name == "--leaf").then(|| Srgba::hex("#006C4F").unwrap());
	/// Paint::resolve_text("fill:var(--leaf);stroke:var(--root)", &leaf)
	/// 	.xpect_eq("fill:#006C4F;stroke:var(--root)");
	/// ```
	pub fn resolve_text(
		text: &str,
		variable: &impl Fn(&str) -> Option<Srgba>,
	) -> String {
		const OPENINGS: [&str; 2] = ["var(", "color-mix("];
		let mut resolved = String::with_capacity(text.len());
		let mut rest = text;
		while let Some(index) = OPENINGS
			.iter()
			.filter_map(|opening| rest.find(opening))
			.min()
		{
			resolved.push_str(&rest[..index]);
			rest = &rest[index..];
			// the paint runs to the bracket closing its first
			let mut depth = 0usize;
			let end = rest
				.char_indices()
				.find(|(_, ch)| {
					match ch {
						'(' => depth += 1,
						')' => depth -= 1,
						_ => {}
					}
					*ch == ')' && depth == 0
				})
				.map_or(rest.len(), |(index, _)| index + 1);
			let written = &rest[..end];
			match Self::read(written)
				.and_then(|paint| paint.resolve(&|_| None, variable))
			{
				Some(paint) => resolved.push_str(&paint.to_string()),
				None => resolved.push_str(written),
			}
			rest = &rest[end..];
		}
		resolved.push_str(rest);
		resolved
	}

	/// Every design token this paint names, a mix's both ends included.
	pub fn tokens(&self) -> Vec<&Token> {
		match self {
			Self::None | Self::Color(_) => Vec::new(),
			Self::Token(token) => vec![token],
			Self::Variable { fallback, .. } => fallback
				.as_ref()
				.map(|fallback| fallback.tokens())
				.unwrap_or_default(),
			Self::Mix { from, to, .. } => {
				from.tokens().into_iter().chain(to.tokens()).collect()
			}
		}
	}

	/// The paint `text` writes, `None` where it writes none.
	pub fn read(text: &str) -> Option<Self> {
		if text == "none" {
			return Some(Self::None);
		}
		if let Some(name) = text.strip_prefix(Self::TOKEN_PREFIX) {
			return DesignTokens::bind(name, &ValueSchema::type_ref::<Color>())
				.ok()
				.map(Self::Token);
		}
		if let Some(digits) = text.strip_prefix('#') {
			return digits
				.chars()
				.all(|ch| ch.is_ascii_hexdigit())
				.then(|| Srgba::hex(digits).ok())
				.flatten()
				.map(Self::Color);
		}
		let (name, inner) = text.strip_suffix(')')?.split_once('(')?;
		match name {
			"rgb" | "rgba" => Self::read_rgb(inner),
			"var" => {
				let (name, fallback) = match inner.split_once(',') {
					Some((name, fallback)) => {
						(name, Self::read(fallback.trim())?.xsome())
					}
					None => (inner, None),
				};
				let name = name.trim();
				let is_name = name.starts_with("--")
					&& !name.contains(|ch: char| {
						ch.is_whitespace() || matches!(ch, '(' | ')')
					});
				is_name.then(|| Self::Variable {
					name: name.into(),
					fallback: fallback.map(Box::new),
				})
			}
			"color-mix" => {
				let parts = Self::split(inner);
				let [space, from, to] = parts.as_slice() else {
					return None;
				};
				let (to, share) = to.rsplit_once(char::is_whitespace)?;
				let share = share.strip_suffix('%')?.parse::<f32>().ok()?;
				(space.split_whitespace().eq(["in", "srgb"])
					&& (0. ..=100.).contains(&share))
				.then_some(())?;
				Self::Mix {
					from: Self::read(from)?.xmap(Box::new),
					to: Self::read(to.trim())?.xmap(Box::new),
					share: Fraction(share / 100.),
				}
				.xsome()
			}
			_ => None,
		}
	}

	/// The channels of an `rgb(..)`, each of 255 or a percentage, and an
	/// optional alpha of one or a percentage.
	fn read_rgb(inner: &str) -> Option<Self> {
		let channels = inner
			.split(|ch: char| ch == ',' || ch == '/' || ch.is_whitespace())
			.filter(|part| !part.is_empty())
			.enumerate()
			.map(|(index, part)| {
				let whole = if index == 3 { 1. } else { 255. };
				match part.strip_suffix('%') {
					Some(percent) => percent.parse::<f32>().ok()? / 100.,
					None => part.parse::<f32>().ok()? / whole,
				}
				.clamp(0., 1.)
				.xsome()
			})
			.collect::<Option<Vec<_>>>()?;
		match channels.as_slice() {
			[red, green, blue] => Srgba::rgb(*red, *green, *blue),
			[red, green, blue, alpha] => {
				Srgba::new(*red, *green, *blue, *alpha)
			}
			_ => return None,
		}
		.xmap(Self::Color)
		.xsome()
	}

	/// The parts of `text` between each comma outside any brackets, trimmed.
	fn split(text: &str) -> Vec<&str> {
		let mut depth = 0usize;
		text.split(|ch: char| {
			match ch {
				'(' => depth += 1,
				')' => depth = depth.saturating_sub(1),
				_ => {}
			}
			ch == ',' && depth == 0
		})
		.map(str::trim)
		.collect()
	}

	/// Two colors mixed in sRGB, each weighed by its alpha as css does, and
	/// held to what can be shown where `share` overshoots.
	fn mix_colors(from: Srgba, to: Srgba, share: f32) -> Srgba {
		let mix = |from: f32, to: f32| from + (to - from) * share;
		let alpha = mix(from.alpha, to.alpha).clamp(0., 1.);
		if alpha == 0. {
			return Srgba::NONE;
		}
		let channel = |start: f32, end: f32| {
			(mix(start * from.alpha, end * to.alpha) / alpha).clamp(0., 1.)
		};
		Srgba::new(
			channel(from.red, to.red),
			channel(from.green, to.green),
			channel(from.blue, to.blue),
			alpha,
		)
	}
}

/// Two colors mix, overshooting as an ease does. Anything with a token or a
/// variable in it is a [`Paint::Mix`], held within its two ends since css can say no
/// more. Between [`Paint::None`] and a paint there is nothing, so that is
/// the second from the start.
impl StableInterpolate for Paint {
	fn interpolate_stable(&self, other: &Self, share: f32) -> Self {
		match (self, other) {
			(Self::Color(from), Self::Color(to)) => {
				Self::Color(Self::mix_colors(*from, *to, share))
			}
			(Self::None, _) | (_, Self::None) => other.clone(),
			_ if self == other || share >= 1. => other.clone(),
			_ if share <= 0. => self.clone(),
			_ => Self::Mix {
				from: Box::new(self.clone()),
				to: Box::new(other.clone()),
				share: Fraction(share),
			},
		}
	}
}

impl From<Srgba> for Paint {
	fn from(color: Srgba) -> Self { Self::Color(color) }
}

impl From<Color> for Paint {
	fn from(color: Color) -> Self { Self::Color(color.to_srgba()) }
}

/// The css text, which [`Paint::parse`] reads back.
impl core::fmt::Display for Paint {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::None => f.write_str("none"),
			Self::Color(color) => f.write_str(&color.to_hex()),
			Self::Token(token) => match DesignTokens::name_of(token) {
				Some(name) => write!(f, "{}{name}", Self::TOKEN_PREFIX),
				None => write!(f, "{}{}", Self::TOKEN_PREFIX, token.key()),
			},
			Self::Variable {
				name,
				fallback: None,
			} => write!(f, "var({name})"),
			Self::Variable {
				name,
				fallback: Some(fallback),
			} => write!(f, "var({name}, {fallback})"),
			Self::Mix { from, to, share } => {
				write!(
					f,
					"color-mix(in srgb, {from}, {to} {}%)",
					**share * 100.
				)
			}
		}
	}
}

/// The css a stylesheet writes, each token the variable the sheet names it
/// by.
impl AsCssValue for Paint {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Token(token) => {
				CssValue::Variable(CssVariable::from_token_key(token.key()))
			}
			Self::Mix { from, to, share } => CssValue::Concat(vec![
				CssValue::expression("color-mix(in srgb, "),
				from.as_css_value()?,
				CssValue::expression(", "),
				to.as_css_value()?,
				CssValue::expression(format!(" {}%)", **share * 100.)),
			]),
			Self::Variable {
				name,
				fallback: Some(fallback),
			} => CssValue::Concat(vec![
				CssValue::expression(format!("var({name}, ")),
				fallback.as_css_value()?,
				CssValue::expression(")"),
			]),
			_ => CssValue::expression(self.to_string()),
		}
		.xok()
	}
}

/// A paint is its text wherever it is stored.
impl serde::Serialize for Paint {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

impl<'de> serde::Deserialize<'de> for Paint {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let text = <SmolStr as serde::Deserialize>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::DesignTokens;
	use crate::style::*;
	use beet_core::prelude::*;
	use bevy::math::StableInterpolate;

	fn paint(text: &str) -> Paint { Paint::parse(text).unwrap() }

	fn between(from: &str, to: &str, share: f32) -> String {
		paint(from)
			.interpolate_stable(&paint(to), share)
			.to_string()
	}

	#[beet_core::test]
	fn reads_back_what_it_writes() {
		for text in [
			"none",
			"#006C4F",
			"#006C4F80",
			"var(--org-beet-leaf)",
			"var(--leaf, #006C4F)",
			"var(--leaf, var(--root, none))",
			"color-mix(in srgb, var(--leaf), #006C4F 25%)",
			"color-mix(in srgb, color-mix(in srgb, var(--a, #000000), var(--b) 10%), var(--c) 25%)",
			"$token:Primary",
			"color-mix(in srgb, $token:Primary, #006C4F 25%)",
		] {
			paint(text).to_string().xpect_eq(text);
		}
	}

	#[beet_core::test]
	fn reads_every_spelling_of_a_color() {
		for text in [
			"#06c",
			"#0066CC",
			"rgb(0, 102, 204)",
			"rgb(0 102 204)",
			"rgb(0% 40% 80%)",
			"rgba(0, 102, 204, 1)",
			"rgb(0 102 204 / 100%)",
		] {
			paint(text).to_string().xpect_eq("#0066CC");
		}
	}

	#[beet_core::test]
	fn refuses_other_text() {
		for text in [
			"",
			"#",
			"#+12",
			"#12345",
			"leaf",
			"var()",
			"var(leaf)",
			"var(--leaf",
			"rgb(1, 2)",
			"color-mix(in oklch, #000, #FFF 10%)",
			"color-mix(in srgb, #000, #FFF 110%)",
			"url(#leaf)",
			"$token:no-such-token",
		] {
			Paint::parse(text)
				.unwrap_err()
				.to_string()
				.xpect_contains(text);
		}
	}

	#[beet_core::test]
	fn mixes_colors() {
		between("#000000", "#FFFFFF", 0.2).xpect_eq("#333333");
		// held to what can be shown past the end
		between("#000000", "#CCCCCC", 1.5).xpect_eq("#FFFFFF");
		// a clear color lends none of its own, as in css
		between("#00000000", "#FF0000", 0.6).xpect_eq("#FF000099");
	}

	#[beet_core::test]
	fn holds_a_mix_to_its_ends() {
		let (from, to) = ("var(--leaf)", "var(--root)");
		between(from, to, -0.1).xpect_eq(from);
		between(from, to, 1.1).xpect_eq(to);
		between(from, from, 0.5).xpect_eq(from);
		between(from, "#006C4F", 0.5)
			.xpect_eq("color-mix(in srgb, var(--leaf), #006C4F 50%)");
	}

	#[beet_core::test]
	fn none_steps() {
		between("none", "#006C4F", 0.).xpect_eq("#006C4F");
		between("#006C4F", "none", 0.1).xpect_eq("none");
	}

	#[beet_core::test]
	fn reads_a_token_by_its_key() {
		paint("$token:org.beet.ui#primary")
			.to_string()
			.xpect_eq("$token:Primary");
		paint("$token:org.beet.ui.declared#LogoBottom")
			.to_string()
			.xpect_eq("$token:LogoBottom");
	}

	/// Any other name is a declared token's, known only in scope.
	#[beet_core::test]
	fn reads_a_declared_token() {
		let paint =
			paint("color-mix(in srgb, $token:LogoBottom, $token:Primary 25%)");
		paint.to_string().xpect_eq(
			"color-mix(in srgb, $token:LogoBottom, $token:Primary 25%)",
		);
		paint
			.tokens()
			.into_iter()
			.map(|token| token.key().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"org.beet.ui.declared#LogoBottom".to_string(),
				"org.beet.ui#primary".to_string(),
			]);
	}

	#[beet_core::test]
	fn resolves_a_token() {
		let primary = |token: &Token| {
			(token == DesignTokens::get("Primary").unwrap())
				.then(|| Srgba::hex("#006C4F").unwrap())
		};
		paint("color-mix(in srgb, $token:Primary, #FFFFFF 50%)")
			.resolve(&primary, &|_| None)
			.unwrap()
			.to_string()
			.xpect_eq("#80B6A7");
		paint("$token:Secondary")
			.resolve(&primary, &|_| None)
			.xpect_none();
	}
}
