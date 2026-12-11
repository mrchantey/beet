//! How text flows and is decorated: its alignment, wrapping, white space,
//! list markers, underlines and blink.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

css_property!(DecorationColor, Color, "text-decoration-color");

canonical_property!(TextAlignProp, TextAlign, "text-align");

canonical_property!(BlinkStyleProp, BlinkStyle, "blink");

canonical_property!(DecorationLineProp, DecorationLine, "text-decoration-line");

canonical_property!(
	DecorationStyleProp,
	DecorationStyle,
	"text-decoration-style"
);

canonical_property!(WhiteSpaceProp, WhiteSpace, "white-space");

canonical_property!(WordBreakProp, WordBreak, "word-break");

canonical_property!(OverflowWrapProp, OverflowWrap, "overflow-wrap");

canonical_property!(ListStyleProp, ListStyle, "list-style-type");

/// How whitespace and line breaks inside a node are handled during text flow.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum WhiteSpace {
	/// Collapse runs of whitespace and wrap lines at the content width.
	#[default]
	Normal,
	/// Preserve whitespace and newlines verbatim, breaking only on `\n`.
	Pre,
	/// Preserve whitespace and newlines but still wrap at the content width,
	/// mapping to CSS `white-space: pre-wrap`. The idiom for a console/log panel
	/// that keeps its own line breaks yet reflows long lines.
	PreWrap,
}

impl AsCssValue for WhiteSpace {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal",
			Self::Pre => "pre",
			Self::PreWrap => "pre-wrap",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// How a word that overflows its line box is broken, mapping to CSS `word-break`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum WordBreak {
	/// Break only at normal word boundaries.
	#[default]
	Normal,
	/// Break an otherwise unbreakable word to avoid overflow (eg a long URL in a
	/// console line).
	BreakWord,
	/// Break between any two characters.
	BreakAll,
}

impl AsCssValue for WordBreak {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal",
			Self::BreakWord => "break-word",
			Self::BreakAll => "break-all",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Whether a word too long for its line may break mid-word, mapping to CSS
/// `overflow-wrap`. Inherited, so a page sets it once for all its prose.
///
/// Unlike [`WordBreak::BreakWord`], `BreakWord` here leaves intrinsic sizing
/// alone: a long code chip in a paragraph wraps, while the same chip in a table
/// cell keeps the cell at its width so the table scrolls rather than shattering
/// its identifiers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum OverflowWrap {
	/// Break only at normal word boundaries.
	#[default]
	Normal,
	/// Break an unbreakable word only when it would overflow its line, without
	/// counting the break toward min-content sizing.
	BreakWord,
	/// As `BreakWord`, but the break also counts toward min-content sizing.
	Anywhere,
}

impl AsCssValue for OverflowWrap {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal",
			Self::BreakWord => "break-word",
			Self::Anywhere => "anywhere",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Marker style for list items, mapping to CSS `list-style-type`.
///
/// Inherited (like CSS), so setting `None` on an ancestor (eg a `<nav>`) strips
/// markers from every descendant list item. The charcell decorator reads the
/// resolved value to decide whether a `<li>` gets a bullet/number.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ListStyle {
	/// Marker chosen from the list kind (`<ul>` bullet, `<ol>` number).
	#[default]
	Auto,
	/// No marker, mapping to CSS `list-style-type: none`.
	None,
}

impl AsCssValue for ListStyle {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			// `Auto` keeps the browser's per-tag default (disc/decimal); only the
			// `None` opt-out needs serializing.
			Self::Auto => "revert",
			Self::None => "none",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// Text alignment within a cell's content area.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum TextAlign {
	/// Align to the left edge.
	#[default]
	Left,
	/// Center within the content area.
	Center,
	/// Align to the right edge.
	Right,
}

/// Which decoration lines a run of text carries.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct DecorationLine {
	/// Draw a line below the text.
	pub underline: bool,
	/// Draw a line above the text.
	pub overline: bool,
	/// Draw a line through the text.
	pub line_through: bool,
}

impl DecorationLine {
	/// No decoration lines.
	pub const DEFAULT: Self = Self {
		underline: false,
		overline: false,
		line_through: false,
	};

	/// Underline only.
	pub fn underline() -> Self {
		Self {
			underline: true,
			overline: false,
			line_through: false,
		}
	}
	/// Overline only.
	pub fn overline() -> Self {
		Self {
			underline: false,
			overline: true,
			line_through: false,
		}
	}
	/// Strikethrough only.
	pub fn line_through() -> Self {
		Self {
			line_through: true,
			underline: false,
			overline: false,
		}
	}
}

/// The style of a decoration line. Terminal support is limited, so all
/// variants render as a plain line.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum DecorationStyle {
	/// A single solid line.
	#[default]
	Solid,
	/// A wavy line.
	Wavy,
	/// A double line.
	Double,
	/// A dashed line.
	Dash,
}

/// Terminal blink attribute. No CSS equivalent; renders only in terminals.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum BlinkStyle {
	/// No blinking.
	#[default]
	None,
	/// Slowly blinking text.
	Blink,
	/// Rapidly blinking text.
	RapidBlink,
}

impl AsCssValue for BlinkStyle {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::None => "none",
			Self::Blink => "blink",
			Self::RapidBlink => "rapid-blink",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

impl TextAlign {
	/// This alignment as svg's `text-anchor` writes it, which anchors a line
	/// of text at a point: the left its start, the center its middle and the
	/// right its end.
	pub fn as_text_anchor(&self) -> &'static str {
		match self {
			Self::Left => "start",
			Self::Center => "middle",
			Self::Right => "end",
		}
	}
}

impl AsCssValue for TextAlign {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Left => "left",
			Self::Center => "center",
			Self::Right => "right",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

impl AsCssValue for DecorationLine {
	fn as_css_value(&self) -> Result<CssValue> {
		let mut parts = Vec::new();
		if self.underline {
			parts.push("underline");
		}
		if self.overline {
			parts.push("overline");
		}
		if self.line_through {
			parts.push("line-through");
		}
		if parts.is_empty() {
			return "none".xmap(CssValue::expression).xok();
		}
		let value = parts.join(" ");
		value.xmap(CssValue::expression).xok()
	}
}

impl AsCssValue for DecorationStyle {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Solid => "solid",
			Self::Wavy => "wavy",
			Self::Double => "double",
			Self::Dash => "dashed",
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(TextAlignProp)
		.insert(DecorationLineProp)
		.insert(WhiteSpaceProp)
		.insert(WordBreakProp)
		.insert(OverflowWrapProp)
		.insert(ListStyleProp)
}
