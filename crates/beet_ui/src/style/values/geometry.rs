//! An element's box: lengths, borders, outlines, corner shapes and
//! elevation, resolved for the terminal as [`BoxStyle`].
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

/// Border and spacing styles for a node's box model.
///
/// Holds per-side border colors and margin/border/padding dimensions.
#[derive(Debug, Default, Clone, PartialEq, SetWith, Component)]
pub struct BoxStyle {
	pub border_left: Option<Color>,
	pub border_right: Option<Color>,
	pub border_top: Option<Color>,
	pub border_bottom: Option<Color>,
	pub border: Spacing,
	pub margin: Spacing,
	pub padding: Spacing,
	/// Explicit content width (CSS `width`); `None` sizes to content. The
	/// charcell engine resolves it to whole cells so a fixed-width control (eg an
	/// `<input>` or a color swatch) keeps its size on the terminal, not just the
	/// web.
	pub width: Option<Length>,
	/// Minimum content width (CSS `min-width`); `None` for no floor. The charcell
	/// engine grows the width up to it, the width twin of [`min_height`](Self::min_height).
	pub min_width: Option<Length>,
	/// Maximum content width (CSS `max-width`); `None` for no cap. The charcell
	/// engine clamps the resolved (or content-sized) width to it, so a
	/// `max-width` reading column caps its measure on the terminal too.
	pub max_width: Option<Length>,
	/// Explicit content height (CSS `height`); `None` sizes to content.
	pub height: Option<Length>,
	/// Minimum content height (CSS `min-height`); `None` for no floor. The
	/// charcell engine grows a node up to it (eg `min-height: 100vh` fills the
	/// terminal window), the terminal twin of the web's viewport-fill.
	pub min_height: Option<Length>,
	/// Maximum content height (CSS `max-height`); `None` for no cap. The charcell
	/// engine clamps the resolved (or content-sized) height to it, the height twin
	/// of [`max_width`](Self::max_width).
	pub max_height: Option<Length>,
	/// Each corner's radius (CSS `border-radius`), resolved from the
	/// [`Shape`] a rule gives the box. A terminal's cells draw no curve, a
	/// pixel surface rounds its background and border by it.
	pub radius: CornerRadii,
	/// The ring outside the border box (CSS `outline`), taking no space.
	pub outline: OutlineStyle,
}

/// The ring drawn round an element's border box, ie a focused button's, which
/// lays nothing out. A pixel surface strokes it outside the box by its
/// offset; a terminal, whose nearest cell outside is another element's, marks
/// the element's own edge cells.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct OutlineStyle {
	/// Its width, none where zero.
	pub width: Length,
	/// Its color, the element's text color where unset.
	pub color: Option<Color>,
	/// The gap between it and the border box.
	pub offset: Length,
}

impl OutlineStyle {
	/// No outline.
	pub const DEFAULT: Self = Self {
		width: Length::DEFAULT,
		color: None,
		offset: Length::DEFAULT,
	};
}

/// The radius of each corner of a box, a [`Shape`]'s corner token resolved
/// onto the corners its edge rounds.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CornerRadii {
	pub top_left: Length,
	pub top_right: Length,
	pub bottom_right: Length,
	pub bottom_left: Length,
}

impl CornerRadii {
	/// Every corner sharp.
	pub const DEFAULT: Self = Self {
		top_left: Length::DEFAULT,
		top_right: Length::DEFAULT,
		bottom_right: Length::DEFAULT,
		bottom_left: Length::DEFAULT,
	};

	/// `corner` on the corners `edge` rounds, as [`Shape`] writes its css.
	pub fn new(corner: Length, edge: &ShapeEdge) -> Self {
		let zero = Length::DEFAULT;
		let [top_left, top_right, bottom_right, bottom_left] = match edge {
			ShapeEdge::None => [corner; 4],
			ShapeEdge::Top => [corner, corner, zero, zero],
			ShapeEdge::End => [zero, corner, corner, zero],
			ShapeEdge::Start => [corner, zero, zero, corner],
			ShapeEdge::Bottom => [zero, zero, corner, corner],
		};
		Self {
			top_left,
			top_right,
			bottom_right,
			bottom_left,
		}
	}
}

impl BoxStyle {
	pub const DEFAULT: Self = Self {
		border_left: None,
		border_right: None,
		border_top: None,
		border_bottom: None,
		border: Spacing::DEFAULT,
		margin: Spacing::DEFAULT,
		padding: Spacing::DEFAULT,
		width: None,
		min_width: None,
		max_width: None,
		height: None,
		min_height: None,
		max_height: None,
		radius: CornerRadii::DEFAULT,
		outline: OutlineStyle::DEFAULT,
	};
	/// Set all four border colors at once.
	pub fn with_border_color(mut self, color: impl Into<Color>) -> Self {
		let color = Some(color.into());
		self.border_left = color;
		self.border_right = color;
		self.border_top = color;
		self.border_bottom = color;
		self
	}
}

impl AsCssValue for f32 {
	fn as_css_value(&self) -> Result<CssValue> {
		CssValue::expression(self.to_string()).xok()
	}
}

impl AsCssValue for u16 {
	fn as_css_value(&self) -> Result<CssValue> {
		CssValue::expression(self.to_string()).xok()
	}
}

impl AsCssValue for u32 {
	fn as_css_value(&self) -> Result<CssValue> {
		CssValue::expression(self.to_string()).xok()
	}
}

impl AsCssValue for i32 {
	fn as_css_value(&self) -> Result<CssValue> {
		CssValue::expression(self.to_string()).xok()
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Length {
	Px(f32),
	Rem(f32),
	Percent(f32),
	// percentage of viewport min
	ViewportMin(f32),
	// percentage of viewport max
	ViewportMax(f32),
	// percentage of viewport width
	ViewportWidth(f32),
	// percentage of viewport height
	ViewportHeight(f32),
}

impl Default for Length {
	fn default() -> Self { Self::DEFAULT }
}

impl Length {
	pub const DEFAULT: Self = Self::Px(0.0);
	/// Pixels per rem, the CSS-standard 16px default font size.
	pub const REM_PIXELS: f32 = 16.0;
	/// Convert to pixels, mapping 1 rem to [`Self::REM_PIXELS`] (16) pixels
	pub fn into_px(self, viewport: Vec2) -> f32 {
		self.into_rem(viewport) * Self::REM_PIXELS
	}
	/// Convert to unit size, mapping [`Self::REM_PIXELS`] (16) pixels to 1 rem
	pub fn into_rem(self, viewport: Vec2) -> f32 {
		match self {
			Self::Px(value) => value / Self::REM_PIXELS,
			Self::Rem(value) => value,
			Self::Percent(value) => {
				value / 100.0 * viewport.y / Self::REM_PIXELS
			}
			Self::ViewportMin(value) => {
				value / 100.0 * viewport.min_element() / Self::REM_PIXELS
			}
			Self::ViewportMax(value) => {
				value / 100.0 * viewport.max_element() / Self::REM_PIXELS
			}
			Self::ViewportWidth(value) => {
				value / 100.0 * viewport.x / Self::REM_PIXELS
			}
			Self::ViewportHeight(value) => {
				value / 100.0 * viewport.y / Self::REM_PIXELS
			}
		}
	}
}

impl core::fmt::Display for Length {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Px(value) => write!(f, "{}px", value),
			Self::Rem(value) => write!(f, "{}rem", value),
			Self::Percent(value) => write!(f, "{}%", value),
			Self::ViewportMin(value) => write!(f, "{}vmin", value),
			Self::ViewportMax(value) => write!(f, "{}vmax", value),
			Self::ViewportWidth(value) => write!(f, "{}vw", value),
			Self::ViewportHeight(value) => write!(f, "{}vh", value),
		}
	}
}

impl AsCssValue for Length {
	fn as_css_value(&self) -> Result<CssValue> {
		CssValue::expression(self.to_string()).xok()
	}
}

#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Elevation {
	pub offset_x: Length,
	pub offset_y: Length,
	pub blur_radius: Length,
	pub spread_radius: Length,
	pub color: Color,
}

impl Default for Elevation {
	fn default() -> Self {
		Elevation {
			offset_x: default(),
			offset_y: default(),
			blur_radius: default(),
			spread_radius: default(),
			color: Color::BLACK,
		}
	}
}

impl AsCssValue for Elevation {
	// box shadow shorthand
	fn as_css_value(&self) -> Result<CssValue> {
		[
			self.offset_x.as_css_value()?.to_string(),
			self.offset_y.as_css_value()?.to_string(),
			self.blur_radius.as_css_value()?.to_string(),
			self.spread_radius.as_css_value()?.to_string(),
			self.color.as_css_value()?.to_string(),
		]
		.into_iter()
		.collect::<Vec<_>>()
		.join(" ")
		.to_string()
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Combined shape token: a corner radius applied to an optional edge.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Shape {
	/// [`Token`] pointing to the corner radius [`Length`] token.
	pub corner: Token,
	pub edge: ShapeEdge,
}

impl AsCssValues for Shape {
	fn suffixes() -> Vec<CssKey> {
		vec![
			CssKey::static_property("tl"),
			CssKey::static_property("tr"),
			CssKey::static_property("br"),
			CssKey::static_property("bl"),
		]
	}

	fn as_css_values(&self) -> Result<Vec<CssValue>> {
		let zero = Length::Px(0.0).as_css_value()?;
		let corner =
			CssVariable::from_token_key(self.corner.key()).xinto::<CssValue>();

		match self.edge {
			ShapeEdge::None => {
				vec![corner.clone(), corner.clone(), corner.clone(), corner]
			}
			ShapeEdge::Top => vec![corner.clone(), corner, zero.clone(), zero],
			ShapeEdge::End => {
				vec![zero.clone(), corner.clone(), corner, zero]
			}
			ShapeEdge::Start => {
				vec![corner.clone(), zero.clone(), zero, corner]
			}
			ShapeEdge::Bottom => {
				vec![zero.clone(), zero, corner.clone(), corner]
			}
		}
		.xok()
	}
}

/// Which edge(s) a shape corner radius applies to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ShapeEdge {
	#[default]
	None,
	Top,
	End,
	Start,
	Bottom,
}
