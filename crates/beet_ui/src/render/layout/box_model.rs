//! The box model every surface lays out with: spacing, borders and the
//! rects they inset.
//!
//! Provides [`BoxModel`] for computing margin/border/padding dimensions,
//! and three draw helpers that fill the corresponding terminal cells.
use crate::prelude::*;
use crate::style::BoxStyle;
use crate::style::Length;
use crate::style::Spacing;
use crate::style::VisualStyle;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::Vec2;

use super::query::CharcellNodeData;

// ── BoxModel ─────────────────────────────────────────────────────────────────

/// The units each side of a box's border reserves, `0` for a side with none,
/// so a node can have just a right border (a sidebar divider) or just a bottom
/// border (an elevated bar) rather than a full box. A terminal's present side
/// is one cell whatever its width ([`SurfaceMetrics::border`]).
#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct BorderSides {
	pub left: u32,
	pub right: u32,
	pub top: u32,
	pub bottom: u32,
}

impl BorderSides {
	/// Whether every side carries a border (a full box, drawn with corners).
	pub fn all(&self) -> bool {
		self.left > 0 && self.right > 0 && self.top > 0 && self.bottom > 0
	}
	/// Whether any side carries a border.
	pub fn any(&self) -> bool {
		self.left > 0 || self.right > 0 || self.top > 0 || self.bottom > 0
	}
	/// Margin-style inset reserved by the present sides.
	pub fn inset(&self) -> URect {
		URect {
			min: UVec2::new(self.left, self.top),
			max: UVec2::new(self.right, self.bottom),
		}
	}
}

/// Pure-data box model computed from a node's box style.
///
/// Describes margin, border, and padding dimensions for a single node, every
/// value in its surface's layout units.
#[derive(Default)]
pub(crate) struct BoxModel {
	pub margin: URect,
	pub border: BorderSides,
	pub padding: URect,
	/// Explicit content width/height in cells (CSS `width`/`height`), `None` to
	/// size to content.
	pub width: Option<u32>,
	pub height: Option<u32>,
	/// Content-width bounds in cells (CSS `min-width`/`max-width`): a floor the
	/// measure and layout passes grow the width up to, and a ceiling they clamp it
	/// down to. `None` for no bound on that side.
	pub min_width: Option<u32>,
	pub max_width: Option<u32>,
	/// Content-height bounds in cells (CSS `min-height`/`max-height`), the height
	/// twins of the width bounds (eg `min-height: 100vh` fills the terminal
	/// window). `None` for no bound on that side.
	pub min_height: Option<u32>,
	pub max_height: Option<u32>,
}

impl BoxModel {
	/// Compute the box model for `node` on `surface`, with no containing block
	/// (the measure context, where a node's containing block is not yet known).
	/// Percentage `width`/`height` stay content-sized; absolute and
	/// viewport-relative lengths resolve.
	pub fn from_node(node: &CharcellNodeData, surface: SurfaceContext) -> Self {
		Self::from_box_style(node.box_style(), surface, None)
	}

	/// Compute the box model for `node` with its `containing` block's content size
	/// known (the layout context), so a percentage `width`/`height` resolves
	/// against the containing block as CSS requires.
	pub fn from_node_in(
		node: &CharcellNodeData,
		surface: SurfaceContext,
		containing: UVec2,
	) -> Self {
		Self::from_box_style(node.box_style(), surface, Some(containing))
	}

	/// Compute the box model from an optional [`BoxStyle`] on `surface`, with an
	/// optional `containing` block content size.
	///
	/// Returns zeroed defaults when `box_style` is `None`. Explicit sizes
	/// resolve through the surface's [`SurfaceMetrics`]: absolute and
	/// viewport-relative lengths always, a percentage against `containing` when
	/// given (the layout pass) and otherwise content-sized (the measure pass,
	/// where the containing block is not yet known, matching how browsers treat
	/// percent against an auto container). So a `width: 100%` table still fills
	/// its column either way: through real percent resolution in layout, or
	/// block flow in measure.
	pub fn from_box_style(
		box_style: Option<&BoxStyle>,
		surface: SurfaceContext,
		containing: Option<UVec2>,
	) -> Self {
		let Some(box_style) = box_style else {
			return Self::default();
		};
		let size = |length: Option<Length>, axis: LayoutAxis| {
			length.and_then(|length| {
				surface.resolve_extent(
					length,
					LengthRole::Size,
					axis,
					containing.map(|containing| axis.of(containing)),
				)
			})
		};
		// a side carries a border when it has a positive width; per-side widths
		// let a rule reserve a single edge (eg `border-right`).
		let border =
			|width: Length| surface.metrics.border_units(width, surface.size);
		Self {
			margin: spacing_rect(&box_style.margin, surface),
			border: BorderSides {
				left: border(box_style.border.left),
				right: border(box_style.border.right),
				top: border(box_style.border.top),
				bottom: border(box_style.border.bottom),
			},
			padding: spacing_rect(&box_style.padding, surface),
			width: size(box_style.width, LayoutAxis::Horizontal),
			height: size(box_style.height, LayoutAxis::Vertical),
			min_width: size(box_style.min_width, LayoutAxis::Horizontal),
			max_width: size(box_style.max_width, LayoutAxis::Horizontal),
			min_height: box_style.min_height.and_then(|length| {
				min_height_extent(length, surface, containing.map(|c| c.y))
			}),
			max_height: size(box_style.max_height, LayoutAxis::Vertical),
		}
	}

	/// Clamp a content width into the node's `min-width`/`max-width`
	/// bounds, or return it unchanged when neither is set. CSS order: the cap
	/// applies first, then the floor wins any conflict. The single point both the
	/// measure and layout passes route a width through, so the bounds apply to
	/// content-sized and explicit widths alike.
	pub fn clamp_width(&self, width: u32) -> u32 {
		let capped = self.max_width.map_or(width, |max| width.min(max));
		self.min_width.map_or(capped, |min| capped.max(min))
	}

	/// Clamp a content height (in cells) into the node's `min-height`/`max-height`
	/// bounds, the height twin of [`clamp_width`](Self::clamp_width).
	pub fn clamp_height(&self, height: u32) -> u32 {
		let capped = self.max_height.map_or(height, |max| height.min(max));
		self.min_height.map_or(capped, |min| capped.max(min))
	}

	/// The rect after subtracting margin from `containing`.
	pub fn border_rect(&self, containing: IRect) -> IRect {
		inset_rect(containing, self.margin)
	}

	/// The rect after subtracting margin and border from `containing`.
	///
	/// Shrinks by each present border side's width.
	pub fn inner_rect(&self, containing: IRect) -> IRect {
		inset_rect(self.border_rect(containing), self.border.inset())
	}

	/// The rect after subtracting margin, border, and padding from `containing`.
	pub fn content_rect(&self, containing: IRect) -> IRect {
		inset_rect(self.inner_rect(containing), self.padding)
	}

	/// The bottom margin.
	pub fn margin_bottom(&self) -> u32 { self.margin.max.y }

	/// Total overhead consumed by margin, border, and padding.
	pub fn overhead(&self) -> UVec2 {
		let margin_x = self.margin.min.x + self.margin.max.x;
		let margin_y = self.margin.min.y + self.margin.max.y;
		let padding_x = self.padding.min.x + self.padding.max.x;
		let padding_y = self.padding.min.y + self.padding.max.y;
		let border_x = self.border.left + self.border.right;
		let border_y = self.border.top + self.border.bottom;
		UVec2::new(
			margin_x + padding_x + border_x,
			margin_y + padding_y + border_y,
		)
	}
}

/// The explicit border-box width/height a child reserves, resolved against its
/// `containing` block's content size, or `None` along an axis the
/// child sizes to content. Used by the layout pass to honor a percent `width`
/// (eg `width: 100%` filling a column, `width: 50%` taking half) that the measure
/// pass left content-sized because the containing block was not yet known.
///
/// CSS `width`/`height` are content-box here, so the child's own margin, border,
/// and padding overhead is added back to give the footprint that goes into its
/// rect — consistent with how [`measure_node`](super::measure_node) builds the
/// intrinsic size from an explicit content size.
pub(crate) fn explicit_box_size(
	node: &CharcellNodeData,
	surface: SurfaceContext,
	containing: UVec2,
) -> (Option<u32>, Option<u32>) {
	let box_model = BoxModel::from_node_in(node, surface, containing);
	let overhead = box_model.overhead();
	(
		// clamp the resolved size into the `min`/`max` bounds (eg a `width: 100%`
		// column capped at its reading measure) before adding the box overhead.
		box_model
			.width
			.map(|width| box_model.clamp_width(width) + overhead.x),
		box_model
			.height
			.map(|height| box_model.clamp_height(height) + overhead.y),
	)
}

/// The bottom margin a node reserves below itself. Block containers
/// drop this from their *last* child so a trailing margin doesn't pad the
/// container's bottom edge — the cross-target equivalent of the web
/// `:last-child { margin-bottom: 0 }` reset (blockquotes, cards, nested lists).
pub(crate) fn node_bottom_margin(
	node: &CharcellNodeData,
	surface: SurfaceContext,
) -> u32 {
	BoxModel::from_node(node, surface).margin_bottom()
}

// ── Drawing ─────────────────────────────────────────────────────────────────

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Resolve a `min-height` [`Length`] on `surface`, against an optional
/// `containing` block height.
///
/// A viewport-relative minimum (`100vh`) is meaningless in an unbounded-height
/// buffer (the stdout [`FlexBuffer`](crate::render::FlexBuffer), whose viewport
/// height is the [auto-grow sentinel](crate::render::AUTO_GROW_VIEWPORT_HEIGHT)): it
/// would force a 65535-row fill. Such a floor resolves to `None` there, so the
/// node stays content-sized; absolute floors (eg `min-height: 10rem`) still
/// apply.
fn min_height_extent(
	length: Length,
	surface: SurfaceContext,
	containing: Option<u32>,
) -> Option<u32> {
	let viewport_relative = matches!(
		length,
		Length::ViewportHeight(_)
			| Length::ViewportMin(_)
			| Length::ViewportMax(_)
	);
	if viewport_relative
		&& surface.size.y >= crate::render::AUTO_GROW_VIEWPORT_HEIGHT
	{
		return None;
	}
	surface.resolve_extent(
		length,
		LengthRole::Size,
		LayoutAxis::Vertical,
		containing,
	)
}

/// Resolve a size [`Length`] along one axis on `surface`, against an optional
/// `containing` block extent on that axis: a height as [`min_height_extent`]
/// does, so a viewport-relative height in the unbounded stdout buffer resolves
/// to `None` rather than a 65535-row extent.
pub(crate) fn axis_extent(
	length: Length,
	surface: SurfaceContext,
	containing: Option<u32>,
	vertical: bool,
) -> Option<u32> {
	match vertical {
		true => min_height_extent(length, surface, containing),
		false => surface.resolve_extent(
			length,
			LengthRole::Size,
			LayoutAxis::Horizontal,
			containing,
		),
	}
}

/// A border at or above this width (in rem) draws with the heavy box-drawing
/// glyphs rather than the light ones. Sits between the thin (1px) and thick
/// (3px) outline tokens so only a deliberately thick rule reads as heavy.
const HEAVY_BORDER_REM: f32 = 0.15;

/// Whether a border of the given width draws heavy. Border widths are
/// pixel-based, so the viewport is irrelevant to the rem conversion.
pub(crate) fn is_heavy(width: crate::style::Length) -> bool {
	width.into_rem(Vec2::ZERO) >= HEAVY_BORDER_REM
}

/// Build a [`VisualStyle`] for one border side from its foreground color and an
/// optional background.
///
/// Border cells are written with [`set_composite`](AsBuffer::set_composite): a
/// `None` background composes over whatever fill sits beneath (used by lone
/// dividers), while `Some` paints the node's own surface under the border (used
/// by full boxes, so a bordered box's edge matches its fill).
pub(crate) fn side_style(
	border_color: Option<Color>,
	background: Option<Color>,
) -> VisualStyle {
	VisualStyle {
		foreground: border_color,
		background,
		..default()
	}
}

/// Resolve a CSS inset (`top`/`right`/`bottom`/`left`) [`Length`] to signed
/// units against the `containing` block size on the inset's axis.
///
/// Unlike width/height, an inset may be negative (shifting the box up/left), so
/// this keeps the sign rather than clamping to zero. It resolves as spacing
/// does, so a terminal doubles a horizontal inset as it doubles horizontal
/// padding. `x_axis` is true for `left`/`right`.
pub(crate) fn inset_units(
	length: Length,
	surface: SurfaceContext,
	containing: u32,
	x_axis: bool,
) -> i32 {
	surface
		.resolve(
			length,
			LengthRole::Spacing,
			LayoutAxis::from_vertical(!x_axis),
			Some(containing),
		)
		.unwrap_or_default()
}

/// Translate a signed rect by `offset` (both corners), the scroll/paint shift.
/// Saturating: layout runs before the clamp pass, so the offset may still be
/// a [`ScrollPosition::END`] jump.
pub(crate) fn translate_rect(rect: IRect, offset: IVec2) -> IRect {
	IRect {
		min: rect.min.saturating_add(offset),
		max: rect.max.saturating_add(offset),
	}
}

/// Inset signed `outer` by the (non-negative) amounts in `insets`, returning the
/// shrunken rect. The `min` edges move inward by the leading insets and the
/// `max` edges by the trailing ones, in signed space so an off-screen or scrolled
/// box stays representable.
///
/// Each axis is inset independently: an axis too small to hold its insets (zero
/// or inverted extent) keeps `outer`'s extent, so content stays visible, while
/// the other axis is still inset.
pub(crate) fn inset_rect(outer: IRect, insets: URect) -> IRect {
	let (left, right) =
		inset_axis(outer.min.x, outer.max.x, insets.min.x, insets.max.x);
	let (top, bottom) =
		inset_axis(outer.min.y, outer.max.y, insets.min.y, insets.max.y);
	IRect {
		min: IVec2::new(left, top),
		max: IVec2::new(right, bottom),
	}
}

/// One axis of [`inset_rect`]: the `(min, max)` span moved inward by the
/// leading and trailing insets, or unchanged when they do not fit.
fn inset_axis(min: i32, max: i32, leading: u32, trailing: u32) -> (i32, i32) {
	let start = min + leading as i32;
	let end = max - trailing as i32;
	if start < end {
		(start, end)
	} else {
		(min, max)
	}
}

/// A [`Spacing`] as a margin-style inset on `surface`, `min` its left and
/// top and `max` its right and bottom. A terminal doubles the horizontal sides
/// so rem units read square in its roughly 2:1 cells.
pub(crate) fn spacing_rect(
	spacing: &Spacing,
	surface: SurfaceContext,
) -> URect {
	let side = |length: Length, axis: LayoutAxis| {
		surface
			.resolve_extent(length, LengthRole::Spacing, axis, None)
			.unwrap_or_default()
	};
	URect {
		min: UVec2::new(
			side(spacing.left, LayoutAxis::Horizontal),
			side(spacing.top, LayoutAxis::Vertical),
		),
		max: UVec2::new(
			side(spacing.right, LayoutAxis::Horizontal),
			side(spacing.bottom, LayoutAxis::Vertical),
		),
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn rect(min: (i32, i32), max: (i32, i32)) -> IRect {
		IRect {
			min: IVec2::new(min.0, min.1),
			max: IVec2::new(max.0, max.1),
		}
	}

	fn insets(min: (u32, u32), max: (u32, u32)) -> URect {
		URect {
			min: UVec2::new(min.0, min.1),
			max: UVec2::new(max.0, max.1),
		}
	}

	#[beet_core::test]
	fn insets_both_axes() {
		inset_rect(rect((0, 0), (10, 10)), insets((1, 2), (3, 4)))
			.xpect_eq(rect((1, 2), (7, 6)));
	}

	/// An axis too small for its insets keeps its extent without dropping the
	/// other axis' insets, so a box too short for its padding still pads its
	/// sides.
	#[beet_core::test]
	fn overflowing_axis_keeps_the_other() {
		inset_rect(rect((0, 0), (20, 4)), insets((6, 3), (6, 3)))
			.xpect_eq(rect((6, 0), (14, 4)));
		inset_rect(rect((0, 0), (4, 20)), insets((3, 6), (3, 6)))
			.xpect_eq(rect((0, 6), (4, 14)));
	}
}
