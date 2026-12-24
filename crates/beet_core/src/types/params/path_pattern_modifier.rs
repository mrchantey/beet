//! [`PathPatternModifier`]: how one segment of a route's path pattern matches.
use crate::prelude::*;

/// Modifier for path pattern segments, aligned with URL Pattern API.
///
/// These modifiers control whether a segment is static or dynamic, and for dynamic
/// segments they control cardinality and greediness:
/// - `Static` - exact string match (default)
/// - `Required` / `Optional` - match exactly one or zero-to-one segments (non-greedy)
/// - `OneOrMore` / `ZeroOrMore` - match one+ or zero+ segments (greedy, consumes rest of path)
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathPatternModifier {
	/// Default - static segment, exact string match
	#[default]
	Static,
	/// Exactly one segment required (`:param`)
	Required,
	/// Zero or one segment (`:param?`)
	Optional,
	/// One or more segments, greedy (`:param+` or `*param`)
	OneOrMore,
	/// Zero or more segments, greedy (`:param*` or `*param?`)
	ZeroOrMore,
}

impl PathPatternModifier {
	/// The dynamic modifier capturing one segment, or `greedy` every remaining
	/// one, which `optional` may match nothing.
	pub fn capture(greedy: bool, optional: bool) -> Self {
		match (greedy, optional) {
			(false, false) => Self::Required,
			(false, true) => Self::Optional,
			(true, false) => Self::OneOrMore,
			(true, true) => Self::ZeroOrMore,
		}
	}

	/// Returns true if this modifier allows zero matches
	pub fn is_optional(&self) -> bool {
		matches!(self, Self::Optional | Self::ZeroOrMore)
	}

	/// Returns true if this modifier is greedy (consumes multiple segments)
	pub fn is_greedy(&self) -> bool {
		matches!(self, Self::OneOrMore | Self::ZeroOrMore)
	}

	/// Returns true if this is a static segment
	pub fn is_static(&self) -> bool { matches!(self, Self::Static) }

	/// The dynamic segment capturing `name` under this modifier as a pattern
	/// spells it, ie `:name?` or `*name`, a static one `name` itself.
	pub fn annotate(&self, name: &str) -> String {
		match self {
			Self::Static => name.into(),
			Self::Required => format!(":{name}"),
			Self::Optional => format!(":{name}?"),
			Self::OneOrMore => format!("*{name}"),
			Self::ZeroOrMore => format!("*{name}?"),
		}
	}
}
