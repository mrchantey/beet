use crate::prelude::*;
use crate::style::VisualStyle;
use beet_core::prelude::*;
use bevy::math::UVec2;

use super::FULLWIDTH_SPACE;
use super::FontScale;
use super::SurfaceContext;
use super::TextMeasure;
use super::measure_block_text;
use super::query::LayoutNode;
use super::to_fullwidth;

/// Compute the intrinsic size of a text node.
///
/// Wraps the text to `max_width` columns and returns `(max_line_width, line_count)`.
/// An empty text node with no generated [`Marker`] reserves nothing, so a node
/// whose bound value is empty hugs its padding/border rather than gaining a
/// phantom content line. A **text field** always holds a cell for its caret past
/// its text, focused or not, so focus never reflows it: a field with nothing
/// typed is still the thing the user clicks into, and a zero-sized box cannot be
/// hit or focused, so the empty `<input>` a generated form emits for a fresh row
/// would be unreachable. A `<select>` keeps its row through its marker: the
/// empty value is submission state, but the marker label is what paints.
pub(crate) fn measure_text(
	node: &LayoutNode,
	max_width: u32,
	surface: SurfaceContext,
) -> UVec2 {
	let value = node
		.value()
		.map(|value| value.to_string())
		.unwrap_or_default();
	let caret = match node.is_text_field() {
		true => {
			TextSetting::of(node.visual_style(), surface).extent(UVec2::ONE)
		}
		false => UVec2::ZERO,
	};
	// what it asks for while empty, a box no narrower once it is typed in
	let hint = node
		.hint()
		.map(|hint| {
			let setting = TextSetting::of(node.visual_style(), surface);
			let columns = text_ext::display_width(hint) as u32;
			UVec2::new(setting.extent(UVec2::new(columns, 1)).x, 0)
		})
		.unwrap_or_default()
		.min(UVec2::new(max_width, 0));
	if value.is_empty() && node.marker().is_none() {
		return caret.max(hint);
	}
	let max_width = match max_width {
		u32::MAX => u32::MAX,
		max_width => max_width.saturating_sub(caret.x).max(caret.x),
	};
	(measure_scaled(node.visual_style(), &value, max_width, surface)
		+ UVec2::new(caret.x, 0))
	.max(hint)
}

/// How text at one style sets on a surface: the terminal's glyph scaling, or
/// a whole multiple of a pixel surface's bitmap face. Lines wrap in columns
/// either way, which this converts to and from the surface's units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextSetting {
	/// The terminal's glyph scaling, always [`FontScale::Normal`] on a face
	/// that scales by multiples instead.
	pub font_scale: FontScale,
	/// The surface's text measure.
	pub measure: TextMeasure,
	/// The multiple of the face the text is set at, `1` in a terminal.
	pub multiple: u32,
}

impl TextSetting {
	/// The setting of text at `style` on `surface`.
	pub fn of(style: &VisualStyle, surface: SurfaceContext) -> Self {
		match surface.text {
			TextMeasure::Cells => Self {
				font_scale: FontScale::of_style(style),
				measure: surface.text,
				multiple: 1,
			},
			measure => Self {
				font_scale: FontScale::Normal,
				measure,
				multiple: measure.scale(style.font_size, &surface.metrics),
			},
		}
	}

	/// The whole columns `units` hold, an unbounded width staying unbounded.
	pub fn columns(&self, units: u32) -> u32 {
		match units {
			u32::MAX => u32::MAX,
			units => self.measure.columns(units, self.multiple),
		}
	}

	/// `columns` by `lines` of text, in units.
	pub fn extent(&self, columns_lines: UVec2) -> UVec2 {
		self.measure.extent(columns_lines, self.multiple)
	}
}

/// Wrap `text` to `max_width` columns and return `(max_line_width, line_count)`.
pub(crate) fn measure_str(text: &str, max_width: u32) -> UVec2 {
	measure_str_spaced(text, max_width, ' ')
}

/// [`measure_str`] joining words with `space` (see [`word_wrap`]).
fn measure_str_spaced(text: &str, max_width: u32, space: char) -> UVec2 {
	let lines = word_wrap(text, max_width, space);
	UVec2::new(
		lines
			.iter()
			.map(|l| text_ext::display_width(l))
			.max()
			.unwrap_or(0) as u32,
		lines.len() as u32,
	)
}

/// Measure `text` at `style` on `surface`, wrapped to `max_width` units: in
/// a terminal the multi-row box-drawing block font above 2em, fullwidth
/// glyphs above 1em, else the plain single-cell measure, on pixels its face
/// at the style's multiple ([`TextSetting`]).
pub(crate) fn measure_scaled(
	style: &VisualStyle,
	text: &str,
	max_width: u32,
	surface: SurfaceContext,
) -> UVec2 {
	let setting = TextSetting::of(style, surface);
	let columns = setting.columns(max_width);
	let measured = match setting.font_scale {
		FontScale::Block => measure_block_text(text, columns),
		FontScale::Wide => {
			measure_str_spaced(&to_fullwidth(text), columns, FULLWIDTH_SPACE)
		}
		FontScale::Normal => measure_str(text, columns),
	};
	setting.extent(measured)
}

/// The insertion caret of a focused text control: a bar on the left edge of the
/// cell the next character lands in.
pub(crate) const CARET: &str = "▏";

// ── Word wrap ─────────────────────────────────────────────────────────────────

/// Split `text` at the first column boundary that reaches `max_cols`.
///
/// Always consumes at least the first character, even when that glyph alone is
/// wider than `max_cols` (a width-2 emoji in a 1-cell column). Without this the
/// hard-break loop in [`word_wrap`] would split off an empty head and spin
/// forever; here the wide glyph simply overflows its undersized column.
fn split_at_display_width(text: &str, max_cols: usize) -> (&str, &str) {
	let mut width = 0;
	let mut byte_idx = text.len();
	for ((i, _), (_, w)) in text.char_indices().zip(char_widths(text.chars())) {
		let w = w as usize;
		// past the first char, stop once adding this glyph would overflow
		if i > 0 && width + w > max_cols {
			byte_idx = i;
			break;
		}
		width += w;
	}
	(&text[..byte_idx], &text[byte_idx..])
}

/// The no-break space, a character rather than a gap: it neither collapses
/// nor breaks in normal flow, so a run of them indents (a tree's guides) where
/// plain spaces would collapse to one.
pub(crate) const NO_BREAK_SPACE: char = '\u{a0}';

/// Whether `ch` collapses into an inter-word gap in normal flow: CSS's
/// document white space (a space, a tab, a segment break) and the
/// [`FULLWIDTH_SPACE`] the scaled path substitutes for a space. Every other
/// character, the [`NO_BREAK_SPACE`] included, is part of a word.
pub(crate) fn collapsible(ch: char) -> bool {
	matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}' | FULLWIDTH_SPACE)
}

/// Wrap `text` to `max_w` columns on word boundaries, joining words with
/// `space`: a plain space normally, the 2-cell [`FULLWIDTH_SPACE`] for fullwidth
/// text so the inter-word gap scales with the glyphs.
pub(crate) fn word_wrap(text: &str, max_w: u32, space: char) -> Vec<String> {
	let max_w = max_w as usize;
	if max_w == 0 {
		return vec![];
	}
	let space_w = unicode_width(space) as usize;
	let mut lines = Vec::new();

	for para in text.split('\n') {
		let mut current = String::new();
		for word in para.split(collapsible).filter(|word| !word.is_empty()) {
			if !current.is_empty()
				&& text_ext::display_width(&current)
					+ space_w + text_ext::display_width(word)
					<= max_w
			{
				current.push(space);
				current.push_str(word);
				continue;
			}
			if !current.is_empty() {
				lines.push(core::mem::take(&mut current));
			}
			// hard-break words longer than the column
			let mut word = word;
			while text_ext::display_width(word) > max_w {
				let (head, tail) = split_at_display_width(word, max_w);
				lines.push(head.to_string());
				word = tail;
			}
			current = word.to_string();
		}
		// Preserve trailing whitespace from original paragraph
		if para.ends_with(collapsible) && !current.is_empty() {
			current.push(space);
		}
		lines.push(current);
	}
	lines
}

pub(crate) fn align_line(line: &str, width: u32, align: TextAlign) -> String {
	let len = text_ext::display_width(line) as u32;
	if len >= width {
		return truncate_to_width(line, width as usize).to_string();
	}
	let left = align_offset(len, width, align);
	let blank = |columns: u32| " ".repeat(columns as usize);
	format!("{}{line}{}", blank(left), blank(width - len - left))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A word longer than its column breaks wherever in the text it stands,
	/// never running past the edge.
	#[beet_core::test]
	fn a_long_word_breaks_after_others() {
		word_wrap("see abcdefghij, ok", 4, ' ').xpect_eq(vec![
			"see".to_string(),
			"abcd".to_string(),
			"efgh".to_string(),
			"ij,".to_string(),
			"ok".to_string(),
		]);
	}

	/// Render a bundle into a 10×1 buffer and return the ANSI output.
	fn render(bundle: impl Bundle) -> String {
		Buffer::render_oneshot_sized(UVec2::new(10, 1), bundle).trim_lines()
	}
	fn render_pluses(bundle: impl Bundle) -> String {
		render(bundle).replace(" ", "+")
	}

	/// [`render`] as plain text, for asserting on painted glyphs alone.
	#[cfg(feature = "keyboard")]
	fn render_plain(bundle: impl Bundle) -> String {
		Buffer::render_oneshot_plain_sized(UVec2::new(10, 1), bundle)
			.trim_lines()
	}

	/// A focused text control paints an insertion caret past its value, so the
	/// field shows where the next character lands; unfocused it paints its value
	/// alone. An empty focused control gets the caret in the cell
	/// [`measure_text`] already reserves for it, so focus never reflows the box.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	fn focused_control_paints_a_caret() {
		render_plain(rsx! { <input {(Value::str("hi"), Focus)}/> })
			.xpect_eq(format!("hi{CARET}"));
		render_plain(rsx! { <input {Value::str("hi")}/> })
			.xpect_eq("hi".to_string());
		render_plain(rsx! { <input {Focus}/> }).xpect_eq(CARET.to_string());
		render_plain(rsx! { <input/> }).xpect_eq(String::new());
	}

	/// A focused `<select>` or checkbox paints its [`Marker`] with no caret:
	/// their state is read and toggled, never typed into.
	#[cfg(feature = "keyboard")]
	#[beet_core::test]
	fn marker_controls_paint_no_caret() {
		render_plain(rsx! { <input type="checkbox" {Focus}/> })
			.xnot()
			.xpect_contains(CARET);
		render_plain(rsx! { <select {Focus}><option>"a"</option></select> })
			.xnot()
			.xpect_contains(CARET);
	}

	/// An empty form control is still a target: a field with nothing typed is
	/// what the user clicks into, and a zero-sized box can be neither hit nor
	/// focused, so it measures the one caret cell a value would fill, whether
	/// it holds no value or an empty one, and a one-line value is the same
	/// single row, the caret's cell past it. Regression for the live TUI, where the blank `<input>` a
	/// generated form emits for a freshly appended row could not be reached at
	/// all, so a new list item could never be named.
	#[beet_core::test]
	fn an_empty_control_keeps_a_caret() {
		// the input's intrinsic size with the given value, or `None` for none
		let size = |value: Option<&'static str>| {
			let mut world = CharcellPlugin::world();
			world.spawn((FlexBuffer::new(20), rsx! { <input type="text"/> }));
			world.run_schedule(PostParseTree);
			let input = world
				.query::<(Entity, &Element)>()
				.iter(&world)
				.find(|(_, element)| element.tag() == "input")
				.map(|(entity, _)| entity)
				.unwrap();
			if let Some(value) = value {
				world.entity_mut(input).insert(Value::str(value));
			}
			world.run_schedule(PostParseTree);
			world.entity(input).get::<IntrinsicSize>().unwrap().0
		};
		size(None).xpect_eq(UVec2::ONE);
		size(Some("")).xpect_eq(UVec2::ONE);
		size(Some("hi")).xpect_eq(UVec2::new(3, 1));
	}

	/// A **control**'s null is nothing typed rather than the word "null", while a
	/// bound text node reads its null as the value it is: the render walker's
	/// rule, now the terminal's too, so an optional field reads the same painted
	/// as it does served.
	#[beet_core::test]
	fn a_control_null_paints_nothing() {
		render(rsx! { <input {Value::Null}/> })
			.xnot()
			.xpect_contains("null");
		render(rsx! { <span>{(Value::Null,)}</span> }).xpect_contains("null");
	}

	// ── Layout ────────────────────────────────────────────────────────────────

	#[beet_core::test]
	fn text_align_left() {
		render_pluses((
			rsx! { "Hi" },
			VisualStyle::default().with_text_align(TextAlign::Left),
		))
		.xpect_snapshot();
	}

	#[beet_core::test]
	fn text_align_right() {
		render_pluses((
			rsx! { "Hi" },
			VisualStyle::default().with_text_align(TextAlign::Right),
		))
		.xpect_snapshot();
	}

	#[beet_core::test]
	fn text_align_center() {
		render_pluses((
			rsx! { "Hi" },
			VisualStyle::default().with_text_align(TextAlign::Center),
		))
		.xpect_snapshot();
	}

	// ── Style ─────────────────────────────────────────────────────────────────

	#[beet_core::test]
	fn foreground_color() {
		let visual = VisualStyle {
			foreground: Some(Color::srgb(1., 0., 0.)),
			..VisualStyle::default()
		};
		render((rsx! { "Hi" }, visual)).xpect_snapshot();
	}

	#[beet_core::test]
	fn text_underline() {
		let visual = VisualStyle {
			decoration_line: DecorationLine::underline(),
			..VisualStyle::default()
		};
		render((rsx! { "Hi" }, visual)).xpect_snapshot();
	}

	// ── Wide character support ────────────────────────────────────────────────

	#[beet_core::test]
	fn wide_char_display_width() {
		// Each CJK character = 2 columns
		text_ext::display_width("中文").xpect_eq(4);
		text_ext::display_width("日本語").xpect_eq(6);
		text_ext::display_width("ＡＢＣ").xpect_eq(6);
		// ASCII is 1 column each
		text_ext::display_width("abc").xpect_eq(3);
	}

	/// A line is cut and padded by the columns it takes, never by its count of
	/// characters.
	#[beet_core::test]
	fn aligns_by_columns() {
		align_line("中文", 6, TextAlign::Left).xpect_eq("中文  ");
		align_line("中文", 6, TextAlign::Right).xpect_eq("  中文");
		align_line("中文", 3, TextAlign::Left).xpect_eq("中");
		align_line("e\u{301}", 3, TextAlign::Center).xpect_eq(" e\u{301} ");
	}

	/// A wide glyph (width-2 emoji) in a 1-cell column hard-breaks without
	/// hanging: each call consumes the glyph, overflowing the undersized
	/// column rather than splitting off an empty head and spinning forever.
	#[beet_core::test]
	fn word_wrap_wide_glyph_in_narrow_column_terminates() {
		// the crates-index status emoji are width-2; at a 1-cell column the old
		// loop never made progress. Reaching here at all proves termination;
		// each glyph lands on its own (overflowing) line, in order.
		word_wrap("🦢🐣🐉", 1, ' ')
			.into_iter()
			.filter(|line| !line.is_empty())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["🦢", "🐣", "🐉"]);
		// a mixed word also terminates and preserves every glyph
		word_wrap("a🦢b", 1, ' ').join("").xpect_contains("🦢");
	}
}
