//! [`Paint`]: what a shape is filled or stroked with.
use crate::prelude::*;
use crate::svg::Scanner;
use bevy::math::StableInterpolate;

/// What a shape is filled or stroked with, written as css writes it.
///
/// Colors mix in sRGB, as both SMIL and css `color-mix(in srgb, ..)` do. A
/// variable's color is unknown until it is shown, so halfway to or from one
/// is a [`Self::Mix`] of the two, which follows a theme as it changes.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use bevy::math::StableInterpolate;
/// let paint = |text| Paint::parse(text).unwrap();
/// paint("#000000")
/// 	.interpolate_stable(&paint("#FFFFFF"), 0.2)
/// 	.to_string()
/// 	.xpect_eq("#333333");
/// paint("var(--leaf)")
/// 	.interpolate_stable(&paint("var(--root)"), 0.25)
/// 	.to_string()
/// 	.xpect_eq("color-mix(in srgb, var(--leaf), var(--root) 25%)");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Default, Clone, PartialEq, Interpolate)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum Paint {
	/// Nothing is painted.
	#[default]
	None,
	/// One color, its text the nearest of 255 levels in each channel.
	Color(Srgba),
	/// The color a css variable holds where this is shown.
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
	/// The paint `text` writes: `none`, a hex color, `rgb(..)`, `var(..)` or
	/// `color-mix(in srgb, ..)`.
	///
	/// # Errors
	/// Errors naming `text` where it is none of them.
	pub fn parse(text: &str) -> Result<Self> {
		Self::read(text.trim()).ok_or_else(|| {
			bevyhow!(
				"`{text}` is no paint, ie `none`, `#006C4F`, `var(--name)` or \
				 `color-mix(in srgb, #006C4F, var(--name) 25%)`"
			)
		})
	}

	/// This paint with every variable replaced by the color `variable`
	/// answers for its name, else by its fallback, and every mix of two
	/// colors mixed, so a renderer reading no css can paint it. `None` where
	/// a variable has neither.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_core::prelude::*;
	/// let leaf = |name: &str| (name == "--leaf").then(|| Srgba::hex("#006C4F").unwrap());
	/// Paint::parse("color-mix(in srgb, var(--leaf), var(--root, #FFFFFF) 50%)")
	/// 	.unwrap()
	/// 	.resolve(&leaf)
	/// 	.unwrap()
	/// 	.to_string()
	/// 	.xpect_eq("#80B6A7");
	/// Paint::parse("var(--root)").unwrap().resolve(&leaf).xpect_none();
	/// ```
	pub fn resolve(
		&self,
		variable: &impl Fn(&str) -> Option<Srgba>,
	) -> Option<Self> {
		match self {
			Self::None | Self::Color(_) => Some(self.clone()),
			Self::Variable { name, fallback } => variable(name)
				.map(Self::Color)
				.or_else(|| fallback.as_ref()?.resolve(variable)),
			Self::Mix { from, to, share } => from
				.resolve(variable)?
				.interpolate_stable(&to.resolve(variable)?, **share)
				.xsome(),
		}
	}

	/// `text` with each `var(..)` and `color-mix(..)` in it written as the
	/// color it [resolves](Self::resolve) to, ie an svg drawn in variable
	/// fills for a raster, which reads no css. One that resolves to nothing
	/// is left as it is.
	///
	/// ```
	/// # use beet_vector::prelude::*;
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
			match Self::read(written).and_then(|paint| paint.resolve(variable))
			{
				Some(paint) => resolved.push_str(&paint.to_string()),
				None => resolved.push_str(written),
			}
			rest = &rest[end..];
		}
		resolved.push_str(rest);
		resolved
	}

	/// The paint `text` writes, `None` where it writes none.
	pub(crate) fn read(text: &str) -> Option<Self> {
		if text == "none" {
			return Some(Self::None);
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
				let parts = Scanner::split(inner, ',');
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
		let mut scanner = Scanner::new(inner);
		let mut channels = Vec::new();
		while !scanner.is_done() {
			let whole = if channels.len() == 3 { 1. } else { 255. };
			let number = scanner.number()?;
			let share = match scanner.eat('%') {
				true => number / 100.,
				false => number / whole,
			};
			channels.push(share.clamp(0., 1.));
			scanner.skip_separator();
			scanner.eat('/');
			scanner.skip_space();
		}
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

/// Two colors mix, overshooting as an ease does. Anything with a variable in
/// it is a [`Paint::Mix`], held within its two ends since css can say no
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

/// A paint is its css text wherever it is stored.
#[cfg(feature = "serde")]
impl serde::Serialize for Paint {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[cfg(feature = "serde")]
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
}
