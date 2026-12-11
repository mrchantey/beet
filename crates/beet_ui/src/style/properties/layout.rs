//! Layout: display, size, spacing, flex and grid, alignment and overflow,
//! resolved for the terminal as [`LayoutStyle`].
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

css_property!(Height, Length, TokenInheritance::NotInherited, "height");

css_property!(
	MinHeight,
	Length,
	TokenInheritance::NotInherited,
	"min-height"
);

css_property!(
	MaxHeight,
	Length,
	TokenInheritance::NotInherited,
	"max-height"
);

css_property!(Width, Length, TokenInheritance::NotInherited, "width");

css_property!(
	MinWidth,
	Length,
	TokenInheritance::NotInherited,
	"min-width"
);

css_property!(
	MaxWidth,
	Length,
	TokenInheritance::NotInherited,
	"max-width"
);

css_property!(Padding, Spacing, TokenInheritance::NotInherited, "padding");

css_property!(GapProp, Length, TokenInheritance::NotInherited, "gap");

// The flex factors: a unitless `f32`, as CSS `<number>`. Absent, an item grows
// by 0 and shrinks by 1, the CSS initial values.
css_property!(
	FlexGrowProp,
	f32,
	TokenInheritance::NotInherited,
	"flex-grow"
);

css_property!(
	FlexShrinkProp,
	f32,
	TokenInheritance::NotInherited,
	"flex-shrink"
);

// The size a flex item starts from before growing or shrinking; absent is
// `auto`, its `width` or content size.
css_property!(
	FlexBasisProp,
	Length,
	TokenInheritance::NotInherited,
	"flex-basis"
);

css_property!(FlexOrderProp, i32, TokenInheritance::NotInherited, "order");

canonical_property!(
	AlignSelfProp,
	AlignSelf,
	TokenInheritance::NotInherited,
	"align-self"
);

canonical_property!(
	DisplayProp,
	Display,
	TokenInheritance::NotInherited,
	"display"
);

canonical_property!(
	BreakAfterProp,
	BreakAfter,
	TokenInheritance::NotInherited,
	"break-after"
);

// overflow-x/-y share the `Overflow` value type, so neither can be the single
// canonical token for it; author rules with `with_value(OverflowXProp, ..)`.
css_property!(
	OverflowXProp,
	Overflow,
	TokenInheritance::NotInherited,
	"overflow-x"
);

css_property!(
	OverflowYProp,
	Overflow,
	TokenInheritance::NotInherited,
	"overflow-y"
);

css_property!(
	MarginProp,
	Spacing,
	TokenInheritance::NotInherited,
	"margin"
);

canonical_property!(
	GridTemplateColumnsProp,
	GridColumns,
	TokenInheritance::NotInherited,
	"grid-template-columns"
);

canonical_property!(
	GridAutoRowsProp,
	GridRows,
	TokenInheritance::NotInherited,
	"grid-auto-rows"
);

canonical_property!(
	JustifyContentProp,
	JustifyContent,
	TokenInheritance::NotInherited,
	"justify-content"
);

canonical_property!(
	AlignItemsProp,
	AlignItems,
	TokenInheritance::NotInherited,
	"align-items"
);

canonical_property!(
	AlignContentProp,
	AlignContent,
	TokenInheritance::NotInherited,
	"align-content"
);

canonical_property!(
	FlexDirectionProp,
	Direction,
	TokenInheritance::NotInherited,
	"flex-direction"
);

canonical_property!(
	FlexWrapProp,
	FlexWrap,
	TokenInheritance::NotInherited,
	"flex-wrap"
);

css_property!(
	RowGapProp,
	Length,
	TokenInheritance::NotInherited,
	"row-gap"
);

css_property!(
	ColumnGapProp,
	Length,
	TokenInheritance::NotInherited,
	"column-gap"
);

// how an absolutely placed box, or a shape, aligns across its containing
// block, beside `align-self` down it
css_property!(
	JustifySelfProp,
	AlignSelf,
	TokenInheritance::NotInherited,
	"justify-self"
);

/// Display algorithm for a node.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Display {
	/// Standard block flow layout.
	#[default]
	Block,
	/// A block-level box that also generates a list marker, mapping to CSS
	/// `display: list-item`. The charcell engine lays it out exactly like
	/// [`Block`](Self::Block) (its marker comes from the decorator, not the
	/// display mode); the web needs `list-item` rather than `block` for a `<li>`
	/// to keep its bullet/number.
	ListItem,
	/// Inline flow layout.
	Inline,
	/// Flexbox layout.
	Flex,
	/// Grid layout: children flow row-major into equal-width column tracks
	/// (see [`GridTracks`]).
	Grid,
	/// Table wrapper (`<table>`): lays its rows out as a column-aligned grid. The
	/// charcell engine drives table layout off this and [`TableCell`](Self::TableCell)
	/// alone — rows and row groups (`<tr>`/`<thead>`/…) are found structurally, so
	/// they need no display of their own.
	Table,
	/// A table cell (`<td>`/`<th>`), mapping to CSS `display: table-cell`.
	TableCell,
	/// Removed from layout entirely (hidden), mapping to CSS `display: none`.
	None,
}

impl AsCssValue for Display {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Block => "block",
			Self::ListItem => "list-item",
			Self::Inline => "inline",
			Self::Flex => "flex",
			Self::Grid => "grid",
			Self::Table => "table",
			Self::TableCell => "table-cell",
			Self::None => "none",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// The column count of a grid container, mapping to CSS
/// `grid-template-columns: repeat(n, minmax(0, 1fr))`. Defaults to the
/// familiar 12-column grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct GridColumns(pub u32);

impl Default for GridColumns {
	fn default() -> Self { Self(12) }
}

impl AsCssValue for GridColumns {
	fn as_css_value(&self) -> Result<CssValue> {
		format!("repeat({}, minmax(0, 1fr))", self.0)
			.xmap(CssValue::expression)
			.xok()
	}
}

/// Row track height of a grid container, mapping to CSS `grid-auto-rows`.
///
/// `Square` (default) sizes each track square: half its column width on the
/// terminal, where a cell is about twice as tall as wide. The web has no
/// square keyword, so it serializes to `auto` (pair with an `aspect-ratio`
/// rule there if squareness matters).
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum GridRows {
	/// Square tracks: row height = column width / 2 in cells.
	#[default]
	Square,
	/// An explicit track height.
	Length(Length),
}

impl GridRows {
	/// The track height in cells for a `column_width`-cell track.
	pub fn cells(&self, column_width: u32, viewport: UVec2) -> u32 {
		match self {
			Self::Square => (column_width / 2).max(1),
			Self::Length(length) => {
				length.into_rem(viewport.as_vec2()).xmap(ops::round).max(1.)
					as u32
			}
		}
	}
}

impl AsCssValue for GridRows {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Square => CssValue::expression("auto").xok(),
			Self::Length(length) => length.as_css_value(),
		}
	}
}

/// Grid track configuration for a `display: grid` container: the column count
/// ("width", defaulting to 12) and row track height ("height", defaulting to
/// square). Gaps come from the shared [`FlexBox`] gap values, like CSS `gap`.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct GridTracks {
	pub columns: GridColumns,
	pub rows: GridRows,
}

impl Default for GridTracks {
	fn default() -> Self { Self::DEFAULT }
}

impl GridTracks {
	pub const DEFAULT: Self = Self {
		columns: GridColumns(12),
		rows: GridRows::Square,
	};
}

/// How content overflowing a node's box is handled along one axis, mapping to
/// CSS `overflow-x`/`overflow-y`.
///
/// `Visible` (default) lets content paint outside the box, the current behavior.
/// The other three clip descendants to the padding box; `Scroll` always reserves
/// a scrollbar gutter, `Auto` only when content overflows (Task 04).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Overflow {
	/// Content is not clipped and may paint outside the box.
	#[default]
	Visible,
	/// Content is clipped to the padding box, no scrolling affordance.
	Hidden,
	/// Content is clipped and always shows a scrollbar.
	Scroll,
	/// Content is clipped and shows a scrollbar only when it overflows.
	Auto,
}

impl Overflow {
	/// Whether this axis clips its overflow (anything but `Visible`).
	pub fn is_clipped(&self) -> bool { !matches!(self, Self::Visible) }

	/// Whether this axis is scrollable (`Scroll` or `Auto`).
	pub fn is_scroll(&self) -> bool {
		matches!(self, Self::Scroll | Self::Auto)
	}
}

impl AsCssValue for Overflow {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Visible => "visible",
			Self::Hidden => "hidden",
			Self::Scroll => "scroll",
			Self::Auto => "auto",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Fragmentation break forced after a box, mapping to CSS `break-after`.
///
/// Only meaningful for paginated media (print); the `@media print` rule that
/// uses it is ignored by the non-web cascade.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum BreakAfter {
	/// No forced break.
	#[default]
	Auto,
	/// Always force a page break after the box.
	Page,
}

impl AsCssValue for BreakAfter {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Auto => "auto",
			Self::Page => "page",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

pub(crate) static LAYOUT_STYLE_DEFAULT: LayoutStyle = LayoutStyle::DEFAULT;

/// Layout properties for a node.
#[derive(Debug, Clone, PartialEq, SetWith, Component)]
pub struct LayoutStyle {
	pub display: Display,
	pub white_space: WhiteSpace,
	pub flex_box: FlexBox,
	/// Grid tracks, read when `display: grid`.
	pub grid: GridTracks,
	pub flex_order: i32,
	/// CSS `flex-grow`: this item's share of a flex line's free space,
	/// defaulting to `0` (no growth).
	pub flex_grow: f32,
	/// CSS `flex-shrink`: how much of a flex line's overflow this item absorbs,
	/// weighted by its base size, defaulting to `1`; `0` holds the item at its
	/// base size.
	pub flex_shrink: f32,
	/// CSS `flex-basis`: the main size a flex item starts from before growing or
	/// shrinking, `None` for `auto` (its `width`/`height`, else its content).
	#[set_with(unwrap_option)]
	pub flex_basis: Option<Length>,
	/// CSS `align-self`: where this box sits down its line, or down its
	/// containing block when out of flow, a shape against its view.
	pub align_self: AlignSelf,
	/// CSS `justify-self`: where an out of flow box sits across its
	/// containing block, a shape against its view.
	pub justify_self: AlignSelf,
	/// Horizontal overflow handling, mapping to CSS `overflow-x`.
	pub overflow_x: Overflow,
	/// Vertical overflow handling, mapping to CSS `overflow-y`.
	pub overflow_y: Overflow,
}

impl Default for LayoutStyle {
	fn default() -> Self { Self::DEFAULT }
}

impl LayoutStyle {
	pub const DEFAULT: Self = Self {
		display: Display::Block,
		white_space: WhiteSpace::Normal,
		flex_box: FlexBox::row(),
		grid: GridTracks::DEFAULT,
		flex_order: 0,
		flex_grow: 0.,
		flex_shrink: 1.,
		flex_basis: None,
		align_self: AlignSelf::Auto,
		justify_self: AlignSelf::Auto,
		overflow_x: Overflow::Visible,
		overflow_y: Overflow::Visible,
	};

	/// Whether either axis clips its overflow.
	pub fn clips(&self) -> bool {
		self.overflow_x.is_clipped() || self.overflow_y.is_clipped()
	}

	/// Set both overflow axes at once (CSS `overflow` shorthand).
	pub fn overflow(mut self, overflow: Overflow) -> Self {
		self.overflow_x = overflow;
		self.overflow_y = overflow;
		self
	}

	/// Create a flex-row layout style.
	pub fn flex_row() -> Self {
		Self {
			display: Display::Flex,
			flex_box: FlexBox::row(),
			..default()
		}
	}

	/// Create a flex-column layout style.
	pub fn flex_col() -> Self {
		Self {
			display: Display::Flex,
			flex_box: FlexBox::col(),
			..default()
		}
	}

	/// Create a grid layout style with the given column count (12 is the
	/// conventional default) and square row tracks.
	pub fn grid(columns: u32) -> Self {
		Self {
			display: Display::Grid,
			grid: GridTracks {
				columns: GridColumns(columns),
				rows: GridRows::Square,
			},
			..default()
		}
	}

	pub fn grid_rows(mut self, rows: GridRows) -> Self {
		self.grid.rows = rows;
		self
	}

	pub fn justify_content(mut self, justify: JustifyContent) -> Self {
		self.flex_box.justify_content = justify;
		self
	}

	pub fn align_items(mut self, align: AlignItems) -> Self {
		self.flex_box.align_items = align;
		self
	}

	pub fn align_content(mut self, align: AlignContent) -> Self {
		self.flex_box.align_content = align;
		self
	}

	pub fn wrap(mut self, wrap: FlexWrap) -> Self {
		self.flex_box.wrap = wrap;
		self
	}

	pub fn row_gap(mut self, gap: Length) -> Self {
		self.flex_box.row_gap = gap;
		self
	}

	pub fn column_gap(mut self, gap: Length) -> Self {
		self.flex_box.column_gap = gap;
		self
	}

	pub fn gap(mut self, gap: Length) -> Self {
		self.flex_box.row_gap = gap;
		self.flex_box.column_gap = gap;
		self
	}
}

/// Flexbox configuration for a node.
///
/// Gaps are stored as [`Length`] (resolution-independent), not pre-rounded
/// cells: a pixel native renderer wants pixels and a viewport-relative gap needs
/// the real viewport, so each target converts at layout time. The charcell
/// engine uses [`FlexBox::row_gap_cells`]/[`FlexBox::column_gap_cells`].
#[derive(Debug, Clone, PartialEq)]
pub struct FlexBox {
	pub direction: Direction,
	pub wrap: FlexWrap,
	pub align_items: AlignItems,
	pub align_content: AlignContent,
	pub justify_content: JustifyContent,
	pub row_gap: Length,
	pub column_gap: Length,
}

impl Default for FlexBox {
	fn default() -> Self { Self::row() }
}

impl FlexBox {
	pub const fn row() -> Self {
		Self {
			direction: Direction::Horizontal,
			wrap: FlexWrap::NoWrap,
			align_items: AlignItems::Start,
			align_content: AlignContent::Start,
			justify_content: JustifyContent::Start,
			row_gap: Length::DEFAULT,
			column_gap: Length::DEFAULT,
		}
	}

	pub const fn col() -> Self {
		Self {
			direction: Direction::Vertical,
			wrap: FlexWrap::NoWrap,
			align_items: AlignItems::Start,
			align_content: AlignContent::Start,
			justify_content: JustifyContent::Start,
			row_gap: Length::DEFAULT,
			column_gap: Length::DEFAULT,
		}
	}

	pub fn wrap(mut self, wrap: FlexWrap) -> Self {
		self.wrap = wrap;
		self
	}

	pub fn align_items(mut self, align: AlignItems) -> Self {
		self.align_items = align;
		self
	}

	pub fn align_content(mut self, align: AlignContent) -> Self {
		self.align_content = align;
		self
	}

	pub fn justify_content(mut self, justify: JustifyContent) -> Self {
		self.justify_content = justify;
		self
	}

	pub fn row_gap(mut self, gap: Length) -> Self {
		self.row_gap = gap;
		self
	}

	pub fn column_gap(mut self, gap: Length) -> Self {
		self.column_gap = gap;
		self
	}

	pub fn gap(mut self, gap: Length) -> Self {
		self.row_gap = gap;
		self.column_gap = gap;
		self
	}

	/// The row gap rounded to whole terminal cells, resolving any
	/// viewport-relative length against `viewport` (in cells).
	pub fn row_gap_cells(&self, viewport: UVec2) -> u32 {
		gap_cells(self.row_gap, viewport)
	}

	/// The column gap rounded to whole terminal cells, resolving any
	/// viewport-relative length against `viewport` (in cells).
	pub fn column_gap_cells(&self, viewport: UVec2) -> u32 {
		gap_cells(self.column_gap, viewport)
	}
}

/// Round a gap [`Length`] to whole terminal cells (1rem ≈ 1 cell), matching how
/// [`Spacing`] insets convert in the charcell box model.
fn gap_cells(gap: Length, viewport: UVec2) -> u32 {
	gap.into_rem(viewport.as_vec2()).xmap(ops::round).max(0.) as u32
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum JustifyContent {
	#[default]
	Start,
	End,
	Center,
	SpaceBetween,
	SpaceEvenly,
	SpaceAround,
}

impl AsCssValue for JustifyContent {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Start => "start",
			Self::End => "end",
			Self::Center => "center",
			Self::SpaceBetween => "space-between",
			Self::SpaceEvenly => "space-evenly",
			Self::SpaceAround => "space-around",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum AlignItems {
	#[default]
	Start,
	End,
	Center,
	Stretch,
	Baseline,
}

impl AsCssValue for AlignItems {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Start => "start",
			Self::End => "end",
			Self::Center => "center",
			Self::Stretch => "stretch",
			Self::Baseline => "baseline",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Where a box sits along one axis of its line, or of its containing block
/// when out of flow, CSS's `align-self` and `justify-self`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum AlignSelf {
	#[default]
	Auto, // inherit from container's align_items
	Start,
	End,
	Center,
	Stretch,
	Baseline,
}

impl AsCssValue for AlignSelf {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Auto => "auto",
			Self::Start => "start",
			Self::End => "end",
			Self::Center => "center",
			Self::Stretch => "stretch",
			Self::Baseline => "baseline",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Direction {
	#[default]
	Horizontal,
	Vertical,
	ViewportMin,
	ViewportMax,
}

impl AsCssValue for Direction {
	fn as_css_value(&self) -> Result<CssValue> {
		// `flex-direction` is the only CSS consumer, so map to its axis keywords.
		// The charcell layout engine reads the [`Direction`] enum directly, not
		// this string, so the viewport-relative variants (charcell-only) collapse
		// to their dominant axis here.
		match self {
			Self::Horizontal | Self::ViewportMin => "row",
			Self::Vertical | Self::ViewportMax => "column",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// How to distribute lines along the cross axis when wrapping.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum AlignContent {
	#[default]
	Start,
	Center,
	End,
	SpaceBetween,
	SpaceAround,
	Stretch,
}

impl AsCssValue for AlignContent {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Start => "start",
			Self::Center => "center",
			Self::End => "end",
			Self::SpaceBetween => "space-between",
			Self::SpaceAround => "space-around",
			Self::Stretch => "stretch",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FlexWrap {
	#[default]
	NoWrap,
	Wrap,
}

impl AsCssValue for FlexWrap {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::NoWrap => "nowrap",
			Self::Wrap => "wrap",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Spacing around an element.
#[derive(Debug, Default, Clone, Copy, PartialEq, SetWith, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Spacing {
	pub top: Length,
	pub right: Length,
	pub bottom: Length,
	pub left: Length,
}

impl Spacing {
	pub const DEFAULT: Self = Self {
		top: Length::DEFAULT,
		right: Length::DEFAULT,
		bottom: Length::DEFAULT,
		left: Length::DEFAULT,
	};

	pub fn all(length: Length) -> Self {
		Self {
			top: length,
			right: length,
			bottom: length,
			left: length,
		}
	}

	/// Create a URect where the min represents left and top,
	/// and the max represents right and bottom
	pub fn rem_urect(&self, viewport: Vec2) -> URect {
		let left = self.left.into_rem(viewport).xmap(ops::round) as u32;
		let right = self.right.into_rem(viewport).xmap(ops::round) as u32;
		let top = self.top.into_rem(viewport).xmap(ops::round) as u32;
		let bottom = self.bottom.into_rem(viewport).xmap(ops::round) as u32;

		URect {
			min: UVec2::new(left, top),
			max: UVec2::new(right, bottom),
		}
	}

	// pub fn horizontal(&self) -> Length { self.left + self.right }
	// pub fn vertical(&self) -> Length { self.top + self.bottom }
}

impl AsCssValue for Spacing {
	fn as_css_value(&self) -> Result<CssValue> {
		format!("{} {} {} {}", self.top, self.right, self.bottom, self.left)
			.xmap(CssValue::expression)
			.xok()
	}
}

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(Height)
		.insert(MinHeight)
		.insert(MaxHeight)
		.insert(Width)
		.insert(MinWidth)
		.insert(MaxWidth)
		.insert(Padding)
		.insert(GapProp)
		.insert(MarginProp)
		.insert(FlexGrowProp)
		.insert(FlexShrinkProp)
		.insert(FlexBasisProp)
		.insert(FlexOrderProp)
		.insert(AlignItemsProp)
		.insert(AlignSelfProp)
		.insert(AlignContentProp)
		.insert(JustifyContentProp)
		.insert(FlexDirectionProp)
		.insert(FlexWrapProp)
		.insert(ColumnGapProp)
		.insert(RowGapProp)
		.insert(DisplayProp)
		.insert(GridTemplateColumnsProp)
		.insert(GridAutoRowsProp)
		.insert(OverflowXProp)
		.insert(OverflowYProp)
		.insert(BreakAfterProp)
		.insert(JustifySelfProp)
}
