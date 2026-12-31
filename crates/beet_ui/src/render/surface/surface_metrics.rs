use crate::style::Length;
use beet_core::prelude::*;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// How a surface's layout unit maps lengths, borders, rows and media: one
/// layout engine sizes every surface, a terminal's cells and a display's pixels
/// alike, reading only these.
///
/// Every surface root carries one, which makes it a surface: the cascade, the
/// measure and the layout run for each.
#[derive(Debug, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component)]
#[require(SurfaceSize, TextMeasure)]
pub struct SurfaceMetrics {
	/// css px a rem is worth, for `rem` lengths.
	pub rem_px: f32,
	/// css px a unit is worth to a width gated media rule.
	pub media_px_per_unit: f32,
	/// Units per css px for sizes, gaps and grid rows.
	pub size: AxisScale,
	/// Units per css px for margin, padding and insets.
	pub spacing: AxisScale,
	/// A present border side's thickness.
	pub border: BorderUnits,
	/// A unit's width to its height, a cell 1:2 and a pixel 1:1, which a
	/// square grid track's rows follow.
	pub unit_aspect: UVec2,
	/// The least height an in-flow block child reserves.
	pub min_block_extent: u32,
	/// The scrollbar gutter, a vertical bar's columns and a horizontal bar's
	/// rows.
	pub scrollbar: UVec2,
	/// Units a window's logical pixel is worth, the scale of the screen it is
	/// on, by which a position its driver gives becomes the surface's own
	/// ([`Self::units_at`]).
	pub window_scale: f32,
}

impl Default for SurfaceMetrics {
	fn default() -> Self { Self::CHARCELL }
}

/// A surface's buffer, whose extent in its units each frame writes into its
/// [`SurfaceSize`].
pub trait SurfaceExtent {
	/// The buffer's extent in its surface's units.
	fn extent(&self) -> UVec2;
}

/// The units a css length becomes on one axis: `round(px * per_px / step) *
/// step`, so a terminal's horizontal spacing comes in whole pairs of cells.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct UnitScale {
	/// Units per css px.
	pub per_px: f32,
	/// The quantum a length rounds to, in units.
	pub step: u32,
}

impl UnitScale {
	/// `per_px` units per css px, in whole units.
	pub const fn new(per_px: f32) -> Self { Self { per_px, step: 1 } }

	/// Rounded to multiples of `step` units.
	pub const fn with_step(mut self, step: u32) -> Self {
		self.step = step;
		self
	}

	/// `px` css px as whole units, signed.
	pub fn quantize(&self, px: f32) -> i32 {
		let step = self.step.max(1) as f32;
		(ops::round(px * self.per_px / step) * step) as i32
	}
}

/// A [`UnitScale`] per axis.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct AxisScale {
	/// The horizontal scale.
	pub x: UnitScale,
	/// The vertical scale.
	pub y: UnitScale,
}

impl AxisScale {
	/// One scale on both axes.
	pub const fn splat(scale: UnitScale) -> Self { Self { x: scale, y: scale } }

	/// The scale along `axis`.
	pub fn axis(&self, axis: LayoutAxis) -> UnitScale {
		match axis {
			LayoutAxis::Horizontal => self.x,
			LayoutAxis::Vertical => self.y,
		}
	}
}

/// A present border side's thickness in units: its resolved width held
/// between `min` and `max`.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct BorderUnits {
	/// The least a present side takes.
	pub min: u32,
	/// The most a side takes, `None` for no cap.
	pub max: Option<u32>,
}

/// What a length sizes, choosing the [`AxisScale`] it resolves by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthRole {
	/// `width`, `height` and their bounds, a gap, a grid row.
	Size,
	/// A margin, a padding, an inset.
	Spacing,
}

/// One axis of a surface's layout space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutAxis {
	/// Along a line, `x`.
	Horizontal,
	/// Across lines, `y`.
	Vertical,
}

impl LayoutAxis {
	/// `Vertical` when `vertical`.
	pub fn from_vertical(vertical: bool) -> Self {
		match vertical {
			true => Self::Vertical,
			false => Self::Horizontal,
		}
	}

	/// `extent`'s component along this axis.
	pub fn of(&self, extent: UVec2) -> u32 {
		match self {
			Self::Horizontal => extent.x,
			Self::Vertical => extent.y,
		}
	}
}

impl SurfaceMetrics {
	/// A terminal cell, twice as tall as it is wide: a rem is a cell, its
	/// horizontal spacing doubled so padding reads square, a present border
	/// one cell whatever its width, a block child at least a row.
	pub const CHARCELL: Self = Self {
		rem_px: Length::REM_PIXELS,
		// a cell is one character, while 16px of proportional web text averages
		// roughly two, so a full rem per cell would read twice as spacious to a
		// breakpoint: tuned so the sidebar's 1024px collapse lands at 90 columns
		media_px_per_unit: 1024. / 90.,
		size: AxisScale::splat(UnitScale::new(1. / Length::REM_PIXELS)),
		spacing: AxisScale {
			x: UnitScale::new(2. / Length::REM_PIXELS).with_step(2),
			y: UnitScale::new(1. / Length::REM_PIXELS),
		},
		border: BorderUnits {
			min: 1,
			max: Some(1),
		},
		unit_aspect: UVec2::new(1, 2),
		min_block_extent: 1,
		scrollbar: UVec2::ONE,
		// a terminal's driver gives its cells
		window_scale: 1.,
	};

	/// A pixel surface whose rem is `rem_px` device pixels, a css px being one
	/// device pixel: lengths and borders as css resolves them, an empty block
	/// taking no height.
	pub const fn pixel(rem_px: f32) -> Self {
		Self {
			rem_px,
			media_px_per_unit: 1.,
			size: AxisScale::splat(UnitScale::new(1.)),
			spacing: AxisScale::splat(UnitScale::new(1.)),
			border: BorderUnits { min: 1, max: None },
			unit_aspect: UVec2::ONE,
			min_block_extent: 0,
			scrollbar: UVec2::splat(4),
			window_scale: 1.,
		}
	}

	/// The same surface on a screen of `scale` device pixels to the css px, every
	/// length, border, bar and glyph that many times as large and its media
	/// rules reading the css px they did.
	pub fn with_scale(mut self, scale: f32) -> Self {
		let grow = |axis: AxisScale| AxisScale {
			x: UnitScale {
				per_px: axis.x.per_px * scale,
				..axis.x
			},
			y: UnitScale {
				per_px: axis.y.per_px * scale,
				..axis.y
			},
		};
		self.size = grow(self.size);
		self.spacing = grow(self.spacing);
		self.media_px_per_unit /= scale;
		self.scrollbar = (self.scrollbar.as_vec2() * scale)
			.round()
			.as_uvec2()
			.max(UVec2::ONE);
		self.window_scale *= scale;
		self
	}

	/// The unit under `position`, a window's in logical pixels from its top
	/// left.
	pub fn units_at(&self, position: Vec2) -> IVec2 {
		(position * self.window_scale).floor().as_ivec2()
	}

	/// Units a pixel of the screen is worth, a pixel of a display being one of
	/// its own.
	pub fn units_per_screen_px(&self) -> Vec2 {
		Vec2::new(self.size.x.per_px, self.size.y.per_px) / self.window_scale
	}

	/// `length` in units of the vertical axis before rounding, the size a
	/// face is set at, a length relative to its surface reading as none.
	pub fn font_units(&self, length: Length) -> f32 {
		let px = match length {
			Length::Px(px) => px,
			Length::Rem(rem) => rem * self.rem_px,
			other => other.into_rem(Vec2::ZERO) * self.rem_px,
		};
		px * self.size.y.per_px
	}

	/// `length` along `axis` in units, signed since an inset may be negative.
	/// A percentage resolves against `containing`, the containing block's
	/// extent on that axis, `None` where it is not yet known; a viewport length
	/// against `viewport`, the surface's extent in units.
	pub fn resolve(
		&self,
		length: Length,
		role: LengthRole,
		axis: LayoutAxis,
		viewport: UVec2,
		containing: Option<u32>,
	) -> Option<i32> {
		let fraction = |percent: f32, extent: u32| {
			ops::round(percent / 100. * extent as f32) as i32
		};
		let scale = match role {
			LengthRole::Size => self.size,
			LengthRole::Spacing => self.spacing,
		}
		.axis(axis);
		match length {
			Length::Px(px) => scale.quantize(px).xsome(),
			Length::Rem(rem) => scale.quantize(rem * self.rem_px).xsome(),
			Length::Percent(percent) => {
				containing.map(|extent| fraction(percent, extent))
			}
			Length::ViewportWidth(percent) => {
				fraction(percent, viewport.x).xsome()
			}
			Length::ViewportHeight(percent) => {
				fraction(percent, viewport.y).xsome()
			}
			Length::ViewportMin(percent) => {
				fraction(percent, viewport.min_element()).xsome()
			}
			Length::ViewportMax(percent) => {
				fraction(percent, viewport.max_element()).xsome()
			}
		}
	}

	/// [`Self::resolve`] held at zero, the size a box or a gap takes.
	pub fn resolve_extent(
		&self,
		length: Length,
		role: LengthRole,
		axis: LayoutAxis,
		viewport: UVec2,
		containing: Option<u32>,
	) -> Option<u32> {
		self.resolve(length, role, axis, viewport, containing)
			.map(|units| units.max(0) as u32)
	}

	/// The units a border side of `width` takes, `0` where it has none.
	/// Percent and viewport widths, which css refuses, count only as present.
	pub fn border_units(&self, width: Length, viewport: UVec2) -> u32 {
		let px = match width {
			Length::Px(px) => px,
			Length::Rem(rem) => rem * self.rem_px,
			other => other.into_px(viewport.as_vec2()),
		};
		if px <= 0. {
			return 0;
		}
		let units =
			(ops::round(px * self.size.x.per_px) as u32).max(self.border.min);
		self.border.max.map_or(units, |max| units.min(max))
	}

	/// The rows of a square grid track `column` units wide, at least one.
	pub fn square_rows(&self, column: u32) -> u32 {
		(column * self.unit_aspect.x / self.unit_aspect.y.max(1)).max(1)
	}

	/// The css px a surface `size` units across is worth to a media rule.
	pub fn media_px(&self, size: UVec2) -> Vec2 {
		size.as_vec2() * self.media_px_per_unit
	}
}

/// A surface's extent in its layout units, the space its root lays out in,
/// written from its buffer each frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Deref, Component, Reflect)]
#[reflect(Component)]
pub struct SurfaceSize(pub UVec2);

/// What layout knows of the surface a tree is laid out on: its extent, its
/// metrics and how its text measures. Read once per surface root and handed
/// down the whole measure and layout walk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceContext {
	/// The surface's extent in units, the viewport its lengths resolve against.
	pub size: UVec2,
	/// How lengths become units.
	pub metrics: SurfaceMetrics,
	/// How text measures in units.
	pub text: TextMeasure,
}

impl SurfaceContext {
	/// A terminal of `size` cells.
	pub fn charcell(size: UVec2) -> Self {
		Self {
			size,
			metrics: SurfaceMetrics::CHARCELL,
			text: TextMeasure::Cells,
		}
	}

	/// The units a column and a line of the page's text take: the step a scroll
	/// moves by, and a terminal's cell or a pixel surface's glyph.
	pub fn line(&self) -> UVec2 {
		self.text
			.cell(self.text.scale(Length::Rem(1.), &self.metrics))
	}

	/// The same surface at another extent, ie the unconstrained space a
	/// measure grants.
	pub fn with_size(mut self, size: UVec2) -> Self {
		self.size = size;
		self
	}

	/// `length` along `axis` for `role`, see [`SurfaceMetrics::resolve`].
	pub fn resolve(
		&self,
		length: Length,
		role: LengthRole,
		axis: LayoutAxis,
		containing: Option<u32>,
	) -> Option<i32> {
		self.metrics
			.resolve(length, role, axis, self.size, containing)
	}

	/// [`Self::resolve`] held at zero.
	pub fn resolve_extent(
		&self,
		length: Length,
		role: LengthRole,
		axis: LayoutAxis,
		containing: Option<u32>,
	) -> Option<u32> {
		self.metrics
			.resolve_extent(length, role, axis, self.size, containing)
	}

	/// A flex or grid `gap` along `axis`, a size rounded to whole units, ie
	/// a `column_gap` is horizontal and a `row_gap` vertical.
	pub fn gap(&self, gap: Length, axis: LayoutAxis) -> u32 {
		self.resolve_extent(gap, LengthRole::Size, axis, None)
			.unwrap_or_default()
	}

	/// The height of a grid row track beneath a `column` units wide, at least
	/// one unit.
	pub fn track_rows(&self, rows: GridRows, column: u32) -> u32 {
		match rows {
			GridRows::Square => self.metrics.square_rows(column),
			GridRows::Length(length) => self
				.resolve_extent(
					length,
					LengthRole::Size,
					LayoutAxis::Vertical,
					None,
				)
				.unwrap_or_default()
				.max(1),
		}
	}
}

use super::TextMeasure;
use crate::style::GridRows;
use bevy::math::Vec2;

#[cfg(test)]
mod test {
	use super::*;

	/// Every length a terminal resolves, as the cell helpers resolved it
	/// before `SurfaceMetrics` replaced them: a size rounds to whole cells,
	/// horizontal spacing to whole pairs, on an 80 by 24 terminal in a 40
	/// cell containing block. A spacing percent or viewport length is one
	/// fraction of its extent, where the helpers doubled it horizontally and
	/// read a viewport in cells as px.
	#[beet_core::test]
	fn charcell_resolves_as_the_cell_helpers() {
		let metrics = SurfaceMetrics::CHARCELL;
		let viewport = UVec2::new(80, 24);
		let resolve = |length, role, axis| {
			metrics
				.resolve(length, role, axis, viewport, Some(40))
				.unwrap()
		};
		use LayoutAxis::*;
		use Length::*;
		use LengthRole::*;
		#[rustfmt::skip]
		let table = [
			// length, size x, spacing x, spacing y
			(Px(0.), 0, 0, 0),
			(Px(1.), 0, 0, 0),
			(Px(3.), 0, 0, 0),
			(Px(8.), 1, 2, 1),
			(Px(16.), 1, 2, 1),
			(Px(24.), 2, 4, 2),
			(Px(-8.), -1, -2, -1),
			(Rem(0.25), 0, 0, 0),
			(Rem(0.5), 1, 2, 1),
			(Rem(1.), 1, 2, 1),
			(Rem(1.5), 2, 4, 2),
			(Rem(2.), 2, 4, 2),
			(Rem(-1.), -1, -2, -1),
			(Percent(50.), 20, 20, 20),
			(ViewportWidth(50.), 40, 40, 40),
			(ViewportHeight(50.), 12, 12, 12),
			(ViewportMin(10.), 2, 2, 2),
			(ViewportMax(10.), 8, 8, 8),
		];
		for (length, size_x, spacing_x, spacing_y) in table {
			(
				resolve(length, Size, Horizontal),
				resolve(length, Spacing, Horizontal),
				resolve(length, Spacing, Vertical),
			)
				.xpect_eq((size_x, spacing_x, spacing_y));
		}
	}

	/// A percentage waits for its containing block, and a size never goes
	/// below zero.
	#[beet_core::test]
	fn extents_wait_and_hold_at_zero() {
		let metrics = SurfaceMetrics::CHARCELL;
		let size = |length, containing| {
			metrics.resolve_extent(
				length,
				LengthRole::Size,
				LayoutAxis::Horizontal,
				UVec2::new(80, 24),
				containing,
			)
		};
		size(Length::Percent(50.), None).xpect_none();
		size(Length::Rem(-2.), None).xpect_eq(Some(0));
	}

	/// A border is a cell whatever its width on a terminal, its own width on
	/// pixels, and a square grid row half a column on cells.
	#[beet_core::test]
	fn borders_and_square_rows() {
		let viewport = UVec2::new(80, 24);
		let cells = SurfaceMetrics::CHARCELL;
		let pixels = SurfaceMetrics::pixel(20.);
		cells.border_units(Length::Px(1.), viewport).xpect_eq(1);
		cells.border_units(Length::Px(3.), viewport).xpect_eq(1);
		cells.border_units(Length::Px(0.), viewport).xpect_eq(0);
		pixels.border_units(Length::Px(3.), viewport).xpect_eq(3);
		pixels.border_units(Length::Px(0.4), viewport).xpect_eq(1);
		cells.square_rows(10).xpect_eq(5);
		pixels.square_rows(10).xpect_eq(10);
	}

	/// A pixel surface's px is a device pixel and its rem its own.
	#[beet_core::test]
	fn pixels_resolve_as_css() {
		let pixels = SurfaceMetrics::pixel(20.);
		let resolve = |length| {
			pixels
				.resolve(
					length,
					LengthRole::Spacing,
					LayoutAxis::Horizontal,
					UVec2::new(135, 240),
					None,
				)
				.unwrap()
		};
		resolve(Length::Px(3.)).xpect_eq(3);
		resolve(Length::Rem(1.5)).xpect_eq(30);
		resolve(Length::ViewportWidth(10.)).xpect_eq(14);
	}

	/// A screen of two device pixels to the css px doubles what a length takes
	/// and what a window's position names, and leaves a media rule reading the
	/// same width.
	#[beet_core::test]
	fn a_scale_grows_units_and_keeps_media() {
		let plain = SurfaceMetrics::pixel(16.);
		let scaled = plain.with_scale(2.);
		let (page, screen) = (UVec2::new(300, 200), UVec2::new(600, 400));
		let rem = |metrics: SurfaceMetrics, page| {
			metrics
				.resolve(
					Length::Rem(1.5),
					LengthRole::Spacing,
					LayoutAxis::Vertical,
					page,
					None,
				)
				.unwrap()
		};
		rem(scaled, screen).xpect_eq(2 * rem(plain, page));
		scaled.border_units(Length::Px(1.), screen).xpect_eq(2);
		scaled.media_px(screen).xpect_eq(plain.media_px(page));
		scaled
			.units_at(Vec2::new(10.5, 3.))
			.xpect_eq(IVec2::new(21, 6));
		scaled.units_per_screen_px().xpect_eq(Vec2::ONE);
	}
}
