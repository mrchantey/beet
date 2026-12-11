//! Cross-platform visual styling for terminal and char-cell renderers.
//!
//! [`VisualStyle`] is the single styling type used by the char-cell renderer
//! and the ANSI escape bridge. Colors are always [bevy `Color`](Color)s; a
//! foreground alpha of `<= 0.5` applies the terminal `dim` attribute. This
//! module also adds the beet_ui-specific [`AsCssValue`]/[`AsCssValues`]
//! implementations for the style sub-types.
use crate::style::AsCssValue;
use crate::style::CssValue;
use crate::style::FontWeight;
use crate::style::Length;
use beet_core::prelude::*;
use core::fmt;
use core::fmt::Write;

// Manual rather than derived so `default()` matches [`VisualStyle::DEFAULT`]: the
// derived `Default` would give `font_size` the `Length` default (`0px`) instead
// of the `1rem` (normal text) the renderer expects.
impl Default for VisualStyle {
	fn default() -> Self { Self::DEFAULT }
}

/// Visual styling for a cell or run of text.
#[derive(Debug, Clone, PartialEq, SetWith, Component)]
pub struct VisualStyle {
	/// In ansi renderers an alpha channel of <50% will apply the `dim` attribute
	#[set_with(unwrap_option, into)]
	pub foreground: Option<Color>,
	/// Background fill color.
	#[set_with(unwrap_option, into)]
	pub background: Option<Color>,
	/// Color of underlines, overlines etc
	pub decoration_color: Option<Color>,
	/// Which decoration lines (underline, overline, strikethrough) are drawn.
	pub decoration_line: DecorationLine,
	/// Visual style of the decoration lines.
	pub decoration_style: DecorationStyle,
	/// Weight of the text, eg bold.
	pub font_weight: FontWeight,
	/// Slant of the text, eg italic.
	pub font_style: FontStyle,
	/// Resolved font size, from the CSS `font-size` cascade. The charcell
	/// renderer scales glyphs by it (see [`FontScale`](crate::render::FontScale)):
	/// text above 1em renders as fullwidth characters, above 2em as the multi-row
	/// box-drawing block font. 1rem == 1 cell, the renderer's unit convention.
	pub font_size: Length,
	/// Blink attribute (terminal only).
	pub blink: BlinkStyle,
	/// Whether the text is visible or hidden.
	pub visibility: Visibility,
	/// Horizontal alignment of text within its content area.
	pub text_align: TextAlign,
}

impl VisualStyle {
	/// The default style, applying no attributes.
	pub const DEFAULT: Self = Self {
		foreground: None,
		background: None,
		decoration_color: None,
		decoration_line: DecorationLine::DEFAULT,
		decoration_style: DecorationStyle::Solid,
		font_weight: FontWeight::Normal,
		font_style: FontStyle::Normal,
		// 1em == normal text; the charcell renderer treats `<= 1rem` as the
		// unscaled single-cell glyph mode.
		font_size: Length::Rem(1.0),
		blink: BlinkStyle::None,
		visibility: Visibility::Visible,
		text_align: TextAlign::Left,
	};

	/// An empty style that applies no attributes.
	pub fn new() -> Self { Self::DEFAULT }

	/// Set the foreground color.
	pub fn fg(mut self, color: impl Into<Color>) -> Self {
		self.foreground = Some(color.into());
		self
	}

	/// Set the background color.
	pub fn on(mut self, color: impl Into<Color>) -> Self {
		self.background = Some(color.into());
		self
	}

	/// Enable the bold attribute.
	pub fn bold(mut self) -> Self {
		self.font_weight = FontWeight::Bold;
		self
	}

	/// Enable the italic attribute.
	pub fn italic(mut self) -> Self {
		self.font_style = FontStyle::Italic;
		self
	}

	/// Dim the style by lowering the foreground alpha to `0.5`, which the
	/// ANSI bridge renders as the terminal `faint` attribute. When no
	/// foreground is set a neutral grey is used.
	pub fn dimmed(mut self) -> Self {
		self.foreground = Some(match self.foreground {
			Some(color) => color.with_alpha(0.5),
			None => Color::srgba(0.6, 0.6, 0.6, 0.5),
		});
		self
	}

	/// Whether the foreground color is set with an alpha of `0.5` or less.
	pub fn dim_foreground(&self) -> bool {
		match self.foreground {
			Some(color) => color.alpha() <= 0.5,
			None => false,
		}
	}

	/// Interpolate toward `to` at `t` in `[0, 1]`.
	///
	/// Colors mix continuously; an unset color is the terminal default,
	/// which has no value to mix through, so it snaps at the halfway point
	/// like the discrete (weight/style/decoration/...) fields, mirroring how
	/// CSS transitions non-interpolable properties.
	pub fn mix(&self, to: &Self, t: f32) -> Self {
		let mix_color =
			|from: &Option<Color>, to: &Option<Color>| match (from, to) {
				(Some(from), Some(to)) => Some(from.mix(to, t)),
				_ if t < 0.5 => *from,
				_ => *to,
			};
		let discrete = if t < 0.5 { self } else { to };
		Self {
			foreground: mix_color(&self.foreground, &to.foreground),
			background: mix_color(&self.background, &to.background),
			decoration_color: mix_color(
				&self.decoration_color,
				&to.decoration_color,
			),
			decoration_line: discrete.decoration_line,
			decoration_style: discrete.decoration_style,
			font_weight: discrete.font_weight.clone(),
			font_style: discrete.font_style,
			font_size: discrete.font_size,
			blink: discrete.blink,
			visibility: discrete.visibility,
			text_align: discrete.text_align,
		}
	}

	/// Approximate whole-element CSS `opacity` for a color-only target: the
	/// foreground (and decoration) blend toward the element's own background
	/// when set — text fades into its surface — and every color otherwise
	/// scales toward black, the terminal's default backdrop. True per-cell
	/// alpha compositing is out of scope for a char grid.
	pub fn apply_opacity(&mut self, opacity: f32) {
		let fade = 1. - opacity.clamp(0., 1.);
		if fade == 0. {
			return;
		}
		let backdrop = self.background.unwrap_or(Color::BLACK);
		self.foreground =
			self.foreground.map(|color| color.mix(&backdrop, fade));
		self.decoration_color = self
			.decoration_color
			.map(|color| color.mix(&backdrop, fade));
		self.background =
			self.background.map(|color| color.mix(&Color::BLACK, fade));
	}

	/// Whether this style would emit no escape codes.
	/// What a terminal paints of this style in words, ie
	/// `fg #9C1F4A bold`, `plain` where it paints nothing.
	pub fn summary(&self) -> String {
		let hex = |color: &Color| color.to_srgba().to_hex();
		[
			self.foreground.map(|color| format!("fg {}", hex(&color))),
			self.background.map(|color| format!("bg {}", hex(&color))),
			self.font_weight.is_bold().then(|| "bold".into()),
			(self.font_style == FontStyle::Italic).then(|| "italic".into()),
			self.decoration_line.underline.then(|| "underline".into()),
			self.decoration_line.overline.then(|| "overline".into()),
			self.decoration_line
				.line_through
				.then(|| "line-through".into()),
			(self.blink != BlinkStyle::None).then(|| "blink".into()),
			(self.visibility == Visibility::Hidden).then(|| "hidden".into()),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<String>>()
		.join(" ")
		.xmap(|summary| match summary.is_empty() {
			true => "plain".into(),
			false => summary,
		})
	}

	pub fn is_plain(&self) -> bool {
		self.foreground.is_none()
			&& self.background.is_none()
			&& self.decoration_color.is_none()
			&& self.decoration_line == DecorationLine::DEFAULT
			&& self.font_weight == FontWeight::Normal
			&& self.font_style == FontStyle::Normal
			&& self.blink == BlinkStyle::None
			&& self.visibility == Visibility::Visible
	}

	/// Write only the SGR changes needed to transition from `prev` to `self`.
	///
	/// If `prev` is `None`, the full style is written unconditionally.
	/// When text attributes or dim-state change, a `RESET` is emitted first and
	/// all colors and attributes are re-applied from scratch to avoid partial
	/// state conflicts (eg `\x1b[22m` clears both bold and faint simultaneously).
	pub fn write_style(
		&self,
		w: &mut (impl Write + ?Sized),
		prev: Option<&VisualStyle>,
	) -> fmt::Result {
		let is_dim = self.dim_foreground();
		let prev_dim = prev.map_or(false, |p| p.dim_foreground());
		let text_changed = prev.map_or(true, |p| {
			p.font_weight != self.font_weight
				|| p.font_style != self.font_style
				|| p.blink != self.blink
				|| p.visibility != self.visibility
				|| p.decoration_line != self.decoration_line
		}) || is_dim != prev_dim;

		// When text attributes changed, reset everything and re-apply from
		// scratch. This avoids the complexity of SGR-off codes interacting
		// (eg BOLD_FAINT_OFF).
		let effective_prev: Option<&VisualStyle> = if text_changed {
			w.write_str(escape::RESET)?;
			None // after RESET, all attributes are cleared
		} else {
			prev
		};

		if self.foreground != effective_prev.and_then(|p| p.foreground) {
			match self.foreground {
				Some(color) => escape::foreground(w, color)?,
				None => w.write_str(escape::RESET_FG)?,
			}
		}
		if self.background != effective_prev.and_then(|p| p.background) {
			match self.background {
				Some(color) => escape::background(w, color)?,
				None => w.write_str(escape::RESET_BG)?,
			}
		}

		// Text attributes and decoration lines — only written when text_changed.
		// RESET already cleared all attributes, so we re-apply only what is active.
		if text_changed {
			if is_dim {
				w.write_str(escape::FAINT)?;
			}
			if self.font_weight.is_bold() {
				w.write_str(escape::BOLD)?;
			}
			if self.font_style == FontStyle::Italic {
				w.write_str(escape::ITALIC)?;
			}
			match self.blink {
				BlinkStyle::None => {}
				BlinkStyle::Blink => w.write_str(escape::BLINK)?,
				BlinkStyle::RapidBlink => w.write_str(escape::RAPID_BLINK)?,
			}
			if self.visibility == Visibility::Hidden {
				w.write_str(escape::HIDDEN)?;
			}
			// Decoration lines: re-apply after reset; absence is the cleared state.
			let dl = self.decoration_line;
			if dl.underline {
				w.write_str(escape::UNDERLINE)?;
			}
			if dl.overline {
				w.write_str(escape::OVERLINE)?;
			}
			if dl.line_through {
				w.write_str(escape::CROSSED_OUT)?;
			}
		}

		Ok(())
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

/// Slant of a run of text, mapping to the CSS `font-style` property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum FontStyle {
	/// Upright text.
	#[default]
	Normal,
	/// Italic (slanted) text.
	Italic,
}

impl AsCssValue for FontStyle {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Normal => "normal",
			Self::Italic => "italic",
		}
		.xmap(CssValue::expression)
		.xok()
	}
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

/// Whether a run of text is visible, mapping to the CSS `visibility` property.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Visibility {
	/// Text is drawn normally.
	#[default]
	Visible,
	/// Text occupies space but is not drawn.
	Hidden,
}

impl AsCssValue for Visibility {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::Visible => "visible",
			Self::Hidden => "hidden",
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

#[cfg(test)]
mod tests {
	use super::*;

	#[beet_core::test]
	fn write_style_transitions_underline_off() {
		// Transitioning from underline=true to underline=false must emit RESET
		// and must NOT re-write UNDERLINE.
		let style_with = VisualStyle {
			decoration_line: DecorationLine::underline(),
			..default()
		};
		let style_without = VisualStyle::default();
		let mut out = String::new();
		style_without
			.write_style(&mut out, Some(&style_with))
			.unwrap();
		out.as_str().xpect_contains("\x1b[0m");
		out.xnot().xpect_contains("\x1b[4m");
	}
}
