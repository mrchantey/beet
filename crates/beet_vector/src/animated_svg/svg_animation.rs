//! [`SvgAnimation`], the form an animated svg animates itself in, and
//! [`SvgAnimationParams`], the param a request chooses it by.
use crate::prelude::*;
use beet_net::prelude::*;

/// The form an animated svg animates itself in, SMIL unless chosen (the
/// glossary's Animated svg). The two never mix in one file, since SMIL starts
/// at a page's `load` and css at its first style, so on a page with no script
/// they would start apart.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_vector::prelude::*;
/// SvgAnimation::parse("css").unwrap().keyword().xpect_eq("css");
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default)]
pub enum SvgAnimation {
	/// SMIL animation elements beside a still copy of the end, every paint
	/// plain hex, so the file reads the same in a page, an `<img>` and a
	/// rasterizer.
	#[default]
	Smil,
	/// css keyframes, the plain styles the end, and a paint following a
	/// palette tone written as that tone's variable, so a themed page's
	/// picture follows a theme change mid animation: the form a themed page
	/// uses.
	Css,
}

impl SvgAnimation {
	/// The form's keyword, `smil` or `css`.
	pub fn keyword(&self) -> &'static str {
		match self {
			Self::Smil => "smil",
			Self::Css => "css",
		}
	}

	/// How the form writes a paint: SMIL plain hex, which it can ease, and
	/// css a palette tone's variable, which it can follow.
	pub(crate) fn paints(&self) -> SvgPaints {
		match self {
			Self::Smil => SvgPaints::Hex,
			Self::Css => SvgPaints::ToneVariables,
		}
	}

	/// The form `keyword` names, `smil` or `css`.
	pub fn parse(keyword: &str) -> Option<Self> {
		match keyword {
			"smil" => Some(Self::Smil),
			"css" => Some(Self::Css),
			_ => None,
		}
	}
}

/// The param choosing the form an `image/svg+xml` render animates in,
/// `--svg-animation=css`.
#[derive(Debug, Default, Clone, Reflect)]
pub struct SvgAnimationParams {
	/// The form the svg animates in, SMIL unless set.
	pub svg_animation: Option<SvgAnimation>,
}

impl SvgAnimationParams {
	/// The key a request chooses its form by, ie `?svg-animation=css`.
	pub const KEY: &str = "svg-animation";

	/// The form `parts` chooses, SMIL where it chooses none.
	///
	/// # Errors
	/// Errors where the param names no form.
	pub fn of(parts: &RequestParts) -> Result<SvgAnimation> {
		parts
			.parse_params::<Self>()?
			.svg_animation
			.unwrap_or_default()
			.xok()
	}
}
