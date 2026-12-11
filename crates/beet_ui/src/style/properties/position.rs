//! Placement out of flow: position, insets, stacking and fallbacks,
//! resolved for the terminal as [`PositionStyle`].
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(
	PositionProp,
	Position,
	TokenInheritance::NotInherited,
	"position"
);

// inset properties; all four feed the same `Length` value type, so plain props.
css_property!(InsetTop, Length, TokenInheritance::NotInherited, "top");

css_property!(InsetRight, Length, TokenInheritance::NotInherited, "right");

css_property!(
	InsetBottom,
	Length,
	TokenInheritance::NotInherited,
	"bottom"
);

css_property!(InsetLeft, Length, TokenInheritance::NotInherited, "left");

css_property!(ZIndexProp, i32, TokenInheritance::NotInherited, "z-index");

canonical_property!(
	PositionTryProp,
	PositionTry,
	TokenInheritance::NotInherited,
	"position-try-fallbacks"
);

/// CSS `position`: how a box is placed relative to normal flow.
///
/// `Static` (default) is normal flow. `Relative` lays out in flow then offsets
/// by the insets. `Absolute`/`Fixed` are removed from flow and placed against a
/// containing block (the nearest positioned ancestor / the viewport). `Sticky`
/// lays out in flow then clamps within its scroll container.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Position {
	/// Normal flow, insets ignored.
	#[default]
	Static,
	/// Normal flow, then offset by the insets; the flow slot is preserved.
	Relative,
	/// Out of flow, placed against the nearest positioned ancestor's padding box.
	Absolute,
	/// Out of flow, placed against the viewport.
	Fixed,
	/// Normal flow, then clamped within the nearest scroll container's scrollport.
	Sticky,
}

impl Position {
	/// Whether the box is removed from its parent's normal flow.
	pub fn is_out_of_flow(&self) -> bool {
		matches!(self, Self::Absolute | Self::Fixed)
	}

	/// Whether the box establishes a containing block for absolute descendants.
	pub fn is_positioned(&self) -> bool { !matches!(self, Self::Static) }
}

impl AsCssValue for Position {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Static => "static",
			Self::Relative => "relative",
			Self::Absolute => "absolute",
			Self::Fixed => "fixed",
			Self::Sticky => "sticky",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// CSS `position-try-fallbacks`: what an out-of-flow box does when the
/// placement its insets give it overflows the scroll port it is shown in.
///
/// `None` (default) leaves it where the insets put it. `FlipBlock` tries the
/// insets mirrored across the block axis (a `top` becoming the same `bottom`),
/// keeping the first placement that fits, else the one with more room; the
/// charcell layout then caps the box to that room, so a dropdown never opens
/// off the screen and a scrolling one scrolls its rows instead.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PositionTry {
	/// The insets are final.
	#[default]
	None,
	/// Mirror `top`/`bottom` when the box would overflow its port.
	FlipBlock,
}

impl AsCssValue for PositionTry {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::None => "none",
			Self::FlipBlock => "flip-block",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Resolved positioning for a node: its [`Position`] and the four inset
/// (`top`/`right`/`bottom`/`left`) lengths, each `None` for CSS `auto`.
///
/// A dedicated component (rather than fields on [`LayoutStyle`]) keeps the common
/// layout style small; only positioned elements carry one. The charcell layout
/// pass reads it to place the box.
#[derive(Debug, Default, Clone, Copy, PartialEq, SetWith, Component)]
pub struct PositionStyle {
	pub position: Position,
	/// `[top, right, bottom, left]`, `None` for `auto`.
	pub inset: [Option<Length>; 4],
	/// CSS `z-index`: stacking order within the parent stacking context. `None`
	/// is `auto` (does not form a stacking context on its own).
	pub z_index: Option<i32>,
	/// CSS `position-try-fallbacks`: the placement to try when the insets
	/// overflow the box's scroll port.
	pub try_fallbacks: PositionTry,
}

impl PositionStyle {
	pub const TOP: usize = 0;
	pub const RIGHT: usize = 1;
	pub const BOTTOM: usize = 2;
	pub const LEFT: usize = 3;

	pub fn top(&self) -> Option<Length> { self.inset[Self::TOP] }
	pub fn right(&self) -> Option<Length> { self.inset[Self::RIGHT] }
	pub fn bottom(&self) -> Option<Length> { self.inset[Self::BOTTOM] }
	pub fn left(&self) -> Option<Length> { self.inset[Self::LEFT] }

	/// Whether this style places the box anywhere but normal static flow.
	pub fn is_positioned(&self) -> bool { self.position.is_positioned() }

	/// Whether the box hangs from its `bottom` inset, growing upward: only a
	/// `bottom` with no `top` anchors that way (with both it stretches, with
	/// neither it sits at the block start).
	pub fn hangs_from_bottom(&self) -> bool {
		self.top().is_none() && self.bottom().is_some()
	}

	/// The insets mirrored across the block axis, `top` and `bottom` swapped:
	/// the placement [`PositionTry::FlipBlock`] tries.
	pub fn flipped_block(mut self) -> Self {
		self.inset.swap(Self::TOP, Self::BOTTOM);
		self
	}
}

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(PositionProp)
		.insert(InsetTop)
		.insert(InsetRight)
		.insert(InsetBottom)
		.insert(InsetLeft)
		.insert(ZIndexProp)
		.insert(PositionTryProp)
}
