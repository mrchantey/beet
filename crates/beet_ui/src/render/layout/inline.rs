//! Inline formatting context: flow a container's inline descendants as a
//! continuous run of styled text.
//!
//! A block-level container whose children are all inline-level (text [`Value`]
//! nodes or `display: inline` elements) establishes an *inline formatting
//! context* (IFC). Rather than each descendant painting itself, the container
//! collects them into ordered `(text, style)` runs, flows the runs into lines
//! — wrapping at the content width and breaking on `\n` — and paints each
//! run's characters with that run's style. This is what lets a paragraph mix
//! plain text, emphasis, links and inline code on the same wrapped line.
use super::text::CARET;
use super::text::NO_BREAK_SPACE;
use super::text::collapsible;
use super::*;
use crate::style::DecorationLine;
use crate::style::Display;
use crate::style::FontWeight;
use crate::style::TextAlign;
use crate::style::VisualStyle;
use crate::style::WhiteSpace;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::UVec2;

/// A contiguous run of text sharing one resolved [`VisualStyle`], sourced from
/// a single descendant node.
pub(crate) struct InlineRun {
	text: String,
	style: VisualStyle,
	entity: Entity,
	/// OSC-8 hyperlink inherited from the nearest `<a>`/`<img>` ancestor.
	link: Option<SmolStr>,
	/// Whether it is a node's own [`Marker`], ie a bullet or a checkbox.
	is_marker: bool,
	/// Whether it is the letter a caret stands before, or the [`CARET`].
	is_under_caret: bool,
}

/// A styled segment of a single flowed line, ready to paint.
pub(crate) struct InlineSpan {
	pub text: String,
	pub style: VisualStyle,
	pub entity: Entity,
	pub link: Option<SmolStr>,
	/// Whether it is the letter a caret stands before, or the [`CARET`].
	pub is_under_caret: bool,
}

/// The rectangle each span of an inline formatting context's text takes,
/// beside the entity whose text it is, recorded on the context's owner by the
/// layout in the owner's layout space. A surface resolves a point to the text
/// under it from these, whatever it painted.
#[derive(Component, Debug, Default, Clone, PartialEq)]
pub struct InlineRects(pub Vec<(Entity, IRect)>);

/// A span of an inline formatting context placed where it paints.
pub(crate) struct PlacedSpan {
	pub span: InlineSpan,
	/// The span's columns by its line, in units, its top left where its first
	/// glyph paints.
	pub rect: IRect,
}

/// Flow `node`'s inline runs into `content_rect` on `surface`, each span
/// placed where it paints: wrapped at the content width, each line aligned
/// and a [`TextSetting`] cell tall. The block font's multi-row glyphs place
/// no spans, painted whole by their owner.
pub(crate) fn place_inline_spans(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	content_rect: IRect,
	surface: SurfaceContext,
) -> (TextSetting, Vec<PlacedSpan>) {
	let setting = TextSetting::of(node.visual_style(), surface);
	let columns = setting.columns(content_rect.width().max(0) as u32);
	let mut runs = collect_inline_runs(node, query);
	match setting.font_scale {
		FontScale::Block => return (setting, Vec::new()),
		FontScale::Wide => widen_runs(&mut runs),
		FontScale::Normal => {}
	}
	let cell = setting.extent(UVec2::ONE).as_ivec2();
	let align = node.visual_style().text_align;
	let mut placed = Vec::new();
	let lines = flow_inline(&runs, columns, InlineWrap::of(node));
	for (row, line) in lines.into_iter().enumerate() {
		let y = content_rect.min.y + row as i32 * cell.y;
		let offset = align_offset(line_width(&line), columns, align) as i32;
		let mut x = content_rect.min.x + offset * cell.x;
		for span in line {
			let width = text_ext::display_width(&span.text) as i32 * cell.x;
			placed.push(PlacedSpan {
				rect: IRect::new(x, y, x + width, y + cell.y),
				span,
			});
			x += width;
		}
	}
	(setting, placed)
}

/// Whether `node` establishes an inline formatting context: a non-flex,
/// non-grid container all of whose in-flow children are
/// [inline-level](LayoutNode::is_inline_level) and none of which is a form
/// control (flex/grid items are blockified, never flowed as text).
///
/// A control is excluded because it is an *atomic* inline box, the terminal's
/// reading of CSS `inline-block`: it paints its own border and padding and its
/// contents are its own business. A marker input is the exception, a
/// checkbox's box being the text `[x]` read on its label's line, as a range's
/// track and a color's swatch are. Flowed as text it loses both — a `<select>`
/// that is the only child of a `<div>` would paint as a bare run of letters with
/// no box, and [`collect_runs_inner`] would splice its open dropdown panel into
/// the same run.
///
/// Out-of-flow children are skipped rather than counted: an absolutely
/// positioned child (a dropdown, a tooltip) is not part of its parent's flow, so
/// it can neither make a container inline nor prevent it from being one.
pub(crate) fn establishes_inline_flow(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
) -> bool {
	if matches!(node.layout_style().display, Display::Flex | Display::Grid) {
		return false;
	}
	let mut any = false;
	for child in node.flow_child_nodes(query) {
		any = true;
		if (child.is_control() && !child.is_marker_input())
			|| child.intrinsic_aspect().is_some()
			|| child.cell_drawing().is_some()
			|| child.picture().is_some()
			|| child.view_content().is_some()
			|| !child.is_inline_level()
		{
			return false;
		}
	}
	any
}

/// Whether the container preserves whitespace and newlines (`white-space: pre`).
pub(crate) fn is_preformatted(node: &LayoutNode) -> bool {
	node.layout_style().white_space == WhiteSpace::Pre
}

/// Cell width reserved on the left for a block list item's [`Marker`].
///
/// Non-zero only for a marker-bearing block container — an `<li>` that holds a
/// nested list, so it cannot flow inline. The marker paints in this gutter and
/// the item's children (label text and the nested list) are inset past it, so
/// nested lists indent one marker-width per level. Inline list items emit their
/// marker through the inline flow instead, and generated leaves like `<hr>`
/// paint it as their whole content, so both return `0`.
pub(crate) fn marker_gutter(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	surface: SurfaceContext,
) -> u32 {
	if establishes_inline_flow(node, query) {
		return 0;
	}
	match node.marker() {
		Some(marker) if node.has_child_nodes(query) => {
			TextSetting::of(node.visual_style(), surface)
				.extent(UVec2::new(text_ext::display_width(marker) as u32, 0))
				.x
		}
		_ => 0,
	}
}

/// Measure an inline formatting context on `surface`: its widest line and
/// its lines, in units. Every run sets at the container's [`TextSetting`].
pub(crate) fn measure_inline_flow(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	available_width: u32,
	surface: SurfaceContext,
) -> UVec2 {
	let setting = TextSetting::of(node.visual_style(), surface);
	let columns = setting.columns(available_width);
	let mut runs = collect_inline_runs(node, query);
	// font-size scaling: above 2em the whole context is one block-font run;
	// above 1em every run is remapped to fullwidth and flows as usual.
	match setting.font_scale {
		FontScale::Block => {
			return setting
				.extent(measure_block_text(&inline_text(&runs), columns));
		}
		FontScale::Wide => widen_runs(&mut runs),
		FontScale::Normal => {}
	}
	let lines = flow_inline(&runs, columns, InlineWrap::of(node));
	let max_w = lines.iter().map(line_width).max().unwrap_or(0);
	setting.extent(UVec2::new(max_w, lines.len() as u32))
}

/// Depth-first collect every descendant text [`Value`] as a styled run, in
/// document order. Each run carries its own resolved style and source entity.
pub(crate) fn collect_inline_runs(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
) -> Vec<InlineRun> {
	let mut runs = Vec::new();
	collect_runs_inner(node, query, None, &mut runs);
	// descendant runs with no background of their own (eg syntax-highlighted
	// spans) inherit the IFC owner's fill, so a `<pre>` background paints behind
	// every run rather than leaving holes where colored spans overwrite it.
	if let Some(background) = node.visual_style().background {
		for run in &mut runs {
			run.style.background.get_or_insert(background);
		}
	}
	runs
}

fn collect_runs_inner(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	link: Option<&str>,
	runs: &mut Vec<InlineRun>,
) {
	// an `<a>`/`<img>` descendant supplies the link for everything beneath it
	let link = node.hyperlink().or(link);
	// generated content (bullet, quote bar, alt text) leads the node's runs
	if let Some(marker) = node.marker().filter(|marker| !marker.is_empty()) {
		runs.push(InlineRun {
			text: marker.to_string(),
			style: node.visual_style().clone(),
			entity: node.entity,
			link: link.map(SmolStr::from),
			is_marker: true,
			is_under_caret: false,
		});
	}
	// a marker input's value is its state, which its marker already paints
	if let Some(value) = node.value().filter(|_| !node.is_marker_input()) {
		let text = value.to_string();
		if !text.is_empty() {
			runs.push(InlineRun {
				text,
				style: node.visual_style().clone(),
				entity: node.entity,
				link: link.map(SmolStr::from),
				is_marker: false,
				is_under_caret: false,
			});
		}
	}
	let first = runs.len();
	// in-flow only: an out-of-flow descendant (an open `<select>`'s dropdown
	// panel, a tooltip) paints as its own positioned box, so flowing its text
	// into this container's run would both duplicate it and wreck the line.
	for child in node.flow_child_nodes(query) {
		collect_runs_inner(&child, query, link, runs);
	}
	if node.is_cell_typed_in() {
		let typed = inline_text(&runs[first..]);
		place_run_caret(node, node.caret_offset(&typed), first, runs);
	}
}

/// Places the caret of the table cell `node` in `runs`, whose text it is from
/// the run `first` on, `offset` bytes into it: the letter after it a run of its
/// own, and past the text a cell either way, the [`CARET`]'s at the end, so
/// moving it sets the text no differently.
fn place_run_caret(
	node: &LayoutNode,
	mut offset: usize,
	first: usize,
	runs: &mut Vec<InlineRun>,
) {
	let mut index = first;
	while let Some(run) = runs.get(index)
		&& offset >= run.text.len()
	{
		offset -= run.text.len();
		index += 1;
	}
	let at_end = index == runs.len();
	if !at_end {
		let run = runs.remove(index);
		let (before, rest) = run.text.split_at(offset);
		let letter = TextLength::grapheme_indices(rest)
			.next()
			.map(|(_, letter)| letter)
			.unwrap_or_default();
		let split = [
			(before, false),
			(letter, true),
			(&rest[letter.len()..], false),
		]
		.into_iter()
		.filter(|(text, _)| !text.is_empty())
		.map(|(text, is_under_caret)| InlineRun {
			text: text.into(),
			style: run.style.clone(),
			entity: run.entity,
			link: run.link.clone(),
			is_marker: run.is_marker,
			is_under_caret,
		});
		runs.splice(index..index, split);
	}
	runs.push(InlineRun {
		text: match at_end {
			true => CARET.into(),
			false => NO_BREAK_SPACE.into(),
		},
		style: node.visual_style().clone(),
		entity: node.entity,
		link: None,
		is_marker: false,
		is_under_caret: at_end,
	});
}

/// Concatenate run texts into the raw string the block font renders.
pub(crate) fn inline_text(runs: &[InlineRun]) -> String {
	runs.iter().map(|run| run.text.as_str()).collect()
}

/// Remap every run to fullwidth glyphs for the wide (> 1em) scale, hardcoding
/// each run bold — thin fullwidth glyphs read spindly, so the weight is baked
/// into the wide render rather than left to the cascade (see the `font` module
/// docs). An underline (eg a wide link) reads poorly under fullwidth glyphs, so
/// the decoration is dropped at this scale; the link color and hover remain.
pub(crate) fn widen_runs(runs: &mut [InlineRun]) {
	for run in runs.iter_mut() {
		run.text = to_fullwidth(&run.text);
		run.style.font_weight = FontWeight::Bold;
		run.style.decoration_line = DecorationLine::DEFAULT;
	}
}

/// How an inline formatting context's lines break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineWrap {
	/// On each newline alone, whitespace kept (`white-space: pre`).
	Preformatted,
	/// On the words that fit, whitespace collapsed.
	Words {
		/// Whether the first run is the owner's own [`Marker`], ie a list
		/// item's bullet, past which, and the checkbox that may follow it,
		/// every later line is indented so the text lines up with itself.
		hang: bool,
	},
}

impl InlineWrap {
	/// How the lines of `node`'s flow break.
	pub fn of(node: &LayoutNode) -> Self {
		match is_preformatted(node) {
			true => Self::Preformatted,
			false => Self::Words {
				hang: node.marker().is_some_and(|marker| !marker.is_empty()),
			},
		}
	}
}

/// Flow `runs` into lines of styled spans, wrapping at `max_w` columns.
///
/// In preformatted mode whitespace and newlines are preserved verbatim;
/// otherwise whitespace is collapsed, lines wrap on word boundaries (hard
/// breaking words longer than the column), and `\n` forces a line break.
pub(crate) fn flow_inline(
	runs: &[InlineRun],
	max_w: u32,
	wrap: InlineWrap,
) -> Vec<Vec<InlineSpan>> {
	// flatten into a (char, run index) stream so styles are cloned per span,
	// not per character.
	let mut chars: Vec<(char, usize)> = Vec::new();
	for (idx, run) in runs.iter().enumerate() {
		for ch in run.text.chars() {
			chars.push((ch, idx));
		}
	}

	let line_chars = match wrap {
		InlineWrap::Preformatted => split_pre_lines(&chars),
		InlineWrap::Words { hang } => {
			// a column too narrow to spare the indent keeps its whole width
			let hang = match hang {
				true => marker_width(runs),
				false => 0,
			};
			let hang = if hang * 2 <= max_w { hang } else { 0 };
			let mut lines = wrap_lines(&chars, max_w, hang);
			for line in lines.iter_mut().skip(1).filter(|_| hang > 0) {
				line.splice(0..0, (0..hang).map(|_| (' ', 0)));
			}
			lines
		}
	};

	line_chars
		.iter()
		.map(|line| group_spans(line, runs))
		.collect()
}

/// The columns the markers leading `runs` take, with the gap after them.
fn marker_width(runs: &[InlineRun]) -> u32 {
	let markers = runs.iter().take_while(|run| run.is_marker).count();
	let (markers, text) = runs.split_at(markers);
	let is_apart = markers
		.last()
		.is_some_and(|marker| !marker.text.ends_with(collapsible))
		&& text
			.first()
			.is_some_and(|text| text.text.starts_with(collapsible));
	text_ext::display_width(&inline_text(markers)) as u32 + is_apart as u32
}

/// Width of a tab stop, matching the web's `tab-size: 4` (Preflight).
const TAB_WIDTH: usize = 4;

/// Split the char stream into lines on `\n`, preserving everything else.
///
/// Tabs are expanded to spaces up to the next [`TAB_WIDTH`] stop, since a raw
/// `\t` left in a cell makes the terminal jump to its own tab stop and overflow
/// the code block's box (the web expands tabs via `tab-size`).
pub(crate) fn split_pre_lines(
	chars: &[(char, usize)],
) -> Vec<Vec<(char, usize)>> {
	let mut lines = Vec::new();
	let mut current = Vec::new();
	let mut col = 0usize;
	for &(ch, idx) in chars {
		match ch {
			'\n' => {
				lines.push(core::mem::take(&mut current));
				col = 0;
			}
			'\t' => {
				let stop = (col / TAB_WIDTH + 1) * TAB_WIDTH;
				while col < stop {
					current.push((' ', idx));
					col += 1;
				}
			}
			_ => {
				let previous = current.last().map(|(previous, _)| *previous);
				col += unicode_width_after(previous, ch) as usize;
				current.push((ch, idx));
			}
		}
	}
	lines.push(current);
	// drop a single trailing empty line: a fenced code block's text ends with a
	// `\n`, which would otherwise render an empty row inside the `<pre>` box and
	// gives it an uneven one-above / two-below gutter.
	if lines.len() > 1 && lines.last().is_some_and(|line| line.is_empty()) {
		lines.pop();
	}
	lines
}

/// Greedy word-wrap of the styled char stream at `first_w` columns, each line
/// after the first `hang` columns narrower, collapsing whitespace and breaking
/// on `\n`.
fn wrap_lines(
	chars: &[(char, usize)],
	first_w: u32,
	hang: u32,
) -> Vec<Vec<(char, usize)>> {
	if first_w == 0 {
		return vec![
			chars.iter().filter(|(c, _)| *c != '\n').copied().collect(),
		];
	}
	let mut lines = Vec::new();
	let mut cur: Vec<(char, usize)> = Vec::new();
	let mut cur_w = 0usize;
	// the collapsed-whitespace gap awaiting the next word: its space char (a
	// 2-cell `FULLWIDTH_SPACE` is preserved so fullwidth runs keep a wide gap)
	// and the style index it belongs to.
	let mut pending_space: Option<(char, usize)> = None;

	let mut i = 0;
	while i < chars.len() {
		let (ch, idx) = chars[i];
		// in normal flow all whitespace (including newlines) collapses to a
		// single inter-word gap; only `white-space: pre` preserves newlines.
		if collapsible(ch) {
			if !cur.is_empty() {
				let space = if ch == FULLWIDTH_SPACE { ch } else { ' ' };
				pending_space = Some((space, idx));
			}
			i += 1;
			continue;
		}
		// gather a word: a maximal run of non-collapsible characters, a
		// no-break space among them painting as the plain space it stands for
		let start = i;
		let mut word_w = 0usize;
		while i < chars.len() && !collapsible(chars[i].0) {
			let previous = (i > start).then(|| chars[i - 1].0);
			word_w += unicode_width_after(previous, chars[i].0) as usize;
			i += 1;
		}
		let word = chars[start..i].iter().map(|&(ch, idx)| match ch {
			NO_BREAK_SPACE => (' ', idx),
			_ => (ch, idx),
		});
		let space_w =
			pending_space.map_or(0, |(c, _)| unicode_width(c) as usize);

		let width_of = |lines: &[Vec<(char, usize)>]| match lines.is_empty() {
			true => first_w as usize,
			false => (first_w - hang) as usize,
		};
		let mut max_w = width_of(&lines);
		// wrap before the word if it would overflow the current line
		if !cur.is_empty() && cur_w + space_w + word_w > max_w {
			lines.push(core::mem::take(&mut cur));
			cur_w = 0;
			pending_space = None;
			max_w = width_of(&lines);
		}
		if let Some((space, space_idx)) = pending_space.take() {
			if !cur.is_empty() {
				cur.push((space, space_idx));
				cur_w += unicode_width(space) as usize;
			}
		}
		if word_w > max_w {
			// hard-break a word longer than the whole column
			for (c, ci) in word {
				let previous = cur.last().map(|(previous, _)| *previous);
				let cw = unicode_width_after(previous, c) as usize;
				if !cur.is_empty() && cur_w + cw > max_w {
					lines.push(core::mem::take(&mut cur));
					cur_w = 0;
					max_w = width_of(&lines);
				}
				cur.push((c, ci));
				cur_w += cw;
			}
		} else {
			cur.extend(word);
			cur_w += word_w;
		}
	}
	lines.push(cur);
	lines
}

/// Coalesce a line's `(char, run index)` pairs into [`InlineSpan`]s, merging
/// adjacent characters that share a run.
fn group_spans(line: &[(char, usize)], runs: &[InlineRun]) -> Vec<InlineSpan> {
	let mut spans: Vec<InlineSpan> = Vec::new();
	let mut last_idx: Option<usize> = None;
	for &(ch, idx) in line {
		if last_idx == Some(idx) {
			spans.last_mut().unwrap().text.push(ch);
		} else {
			spans.push(InlineSpan {
				text: ch.to_string(),
				style: runs[idx].style.clone(),
				entity: runs[idx].entity,
				link: runs[idx].link.clone(),
				is_under_caret: runs[idx].is_under_caret,
			});
			last_idx = Some(idx);
		}
	}
	spans
}

/// Total display width of a flowed line.
pub(crate) fn line_width(line: &Vec<InlineSpan>) -> u32 {
	line.iter()
		.map(|span| text_ext::display_width(&span.text) as u32)
		.sum()
}

/// Leading-column offset for a line of `line_w` columns within `width`.
pub(crate) fn align_offset(line_w: u32, width: u32, align: TextAlign) -> u32 {
	let pad = width.saturating_sub(line_w);
	match align {
		TextAlign::Left => 0,
		TextAlign::Right => pad,
		TextAlign::Center => pad / 2,
	}
}

/// Truncate `text` to at most `max_cols` display columns.
pub(crate) fn truncate_to_width(text: &str, max_cols: usize) -> &str {
	let mut width = 0;
	for ((i, _), (_, w)) in text.char_indices().zip(char_widths(text.chars())) {
		let w = w as usize;
		if width + w > max_cols {
			return &text[..i];
		}
		width += w;
	}
	text
}

#[cfg(test)]
mod tests {
	use super::*;

	const WORDS: InlineWrap = InlineWrap::Words { hang: false };

	fn run(text: &str) -> InlineRun {
		InlineRun {
			text: text.to_string(),
			style: VisualStyle::default(),
			entity: Entity::PLACEHOLDER,
			link: None,
			is_marker: false,
			is_under_caret: false,
		}
	}

	/// Flatten flowed lines back to plain strings for assertions.
	fn lines_text(lines: &[Vec<InlineSpan>]) -> Vec<String> {
		lines
			.iter()
			.map(|line| {
				line.iter()
					.map(|span| span.text.as_str())
					.collect::<String>()
			})
			.collect()
	}

	#[beet_core::test]
	fn flows_runs_onto_one_line() {
		let runs = [run("Hello "), run("world"), run("!")];
		lines_text(&flow_inline(&runs, 40, WORDS))
			.xpect_eq(vec!["Hello world!".to_string()]);
	}

	#[beet_core::test]
	fn wraps_at_column_width() {
		let runs = [run("one two three four")];
		// width 7 wraps after each ~word
		lines_text(&flow_inline(&runs, 7, WORDS)).xpect_eq(vec![
			"one two".to_string(),
			"three".to_string(),
			"four".to_string(),
		]);
	}

	/// A list item's later lines start under its text, not its bullet.
	#[beet_core::test]
	fn hangs_lines_past_a_marker() {
		let marker = |text| InlineRun {
			is_marker: true,
			..run(text)
		};
		let runs = [marker("• "), run("one two three abcdefgh")];
		lines_text(&flow_inline(&runs, 7, InlineWrap::Words { hang: true }))
			.xpect_eq(vec![
				"• one".to_string(),
				"  two".to_string(),
				"  three".to_string(),
				"  abcde".to_string(),
				"  fgh".to_string(),
			]);
		// nor its checkbox
		let runs = [marker("• "), marker("[ ]"), run(" one two")];
		lines_text(&flow_inline(&runs, 12, InlineWrap::Words { hang: true }))
			.xpect_eq(vec!["• [ ] one".to_string(), "      two".to_string()]);
	}

	#[beet_core::test]
	fn collapses_whitespace_across_runs() {
		// trailing space in one run + leading space in next collapse to one
		let runs = [run("foo   "), run("   bar")];
		lines_text(&flow_inline(&runs, 40, WORDS))
			.xpect_eq(vec!["foo bar".to_string()]);
	}

	/// A no-break space is a character, not a gap: a leading run of them
	/// indents rather than collapsing away, and the pair it joins never wraps
	/// apart; each paints as the plain space it stands for.
	#[beet_core::test]
	fn no_break_spaces_neither_collapse_nor_break() {
		let runs = [run("\u{a0}\u{a0}└\u{a0}leaf")];
		lines_text(&flow_inline(&runs, 40, WORDS))
			.xpect_eq(vec!["  └ leaf".to_string()]);
		let runs = [run("one two\u{a0}three")];
		lines_text(&flow_inline(&runs, 9, WORDS))
			.xpect_eq(vec!["one".to_string(), "two three".to_string()]);
	}

	#[beet_core::test]
	fn hard_breaks_overlong_word() {
		let runs = [run("abcdefghij")];
		lines_text(&flow_inline(&runs, 4, WORDS)).xpect_eq(vec![
			"abcd".to_string(),
			"efgh".to_string(),
			"ij".to_string(),
		]);
	}

	#[beet_core::test]
	fn newline_collapses_to_space_in_normal_mode() {
		let runs = [run("a\nb")];
		lines_text(&flow_inline(&runs, 40, WORDS))
			.xpect_eq(vec!["a b".to_string()]);
	}

	#[beet_core::test]
	fn preformatted_preserves_whitespace_and_newlines() {
		let runs = [run("fn  main()\n    body")];
		lines_text(&flow_inline(&runs, 4, InlineWrap::Preformatted))
			.xpect_eq(vec!["fn  main()".to_string(), "    body".to_string()]);
	}

	#[beet_core::test]
	fn preformatted_expands_tabs_to_stops() {
		// tabs advance to the next 4-column stop rather than leaking a raw `\t`
		// that the terminal would re-expand and overflow the code block.
		let runs = [run("\tfn\tx")];
		lines_text(&flow_inline(&runs, 40, InlineWrap::Preformatted))
			.xpect_eq(vec!["    fn  x".to_string()]);
	}

	#[beet_core::test]
	fn spans_keep_their_run_style() {
		let mut italic = VisualStyle::default();
		italic = italic.italic();
		let runs = [run("plain "), InlineRun {
			text: "fancy".to_string(),
			style: italic.clone(),
			entity: Entity::PLACEHOLDER,
			link: None,
			is_marker: false,
			is_under_caret: false,
		}];
		let lines = flow_inline(&runs, 40, WORDS);
		// one line, two spans: "plain " (default) and "fancy" (italic)
		let line = &lines[0];
		line.len().xpect_eq(2);
		line[1].text.as_str().xpect_eq("fancy");
		line[1].style.clone().xpect_eq(italic);
	}
}

/// End-to-end pipeline tests: parse a tree, run the full charcell pipeline,
/// and assert the flowed plain-text output.
#[cfg(test)]
mod pipeline_tests {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	fn render(size: UVec2, bundle: impl Bundle) -> String {
		Buffer::render_oneshot_plain_sized(size, bundle)
			.trim_lines()
			.lines()
			.map(|line| line.trim_end())
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[beet_core::test]
	fn paragraph_flows_mixed_inline_children() {
		// text, emphasis and trailing text flow onto one continuous line
		render(
			UVec2::new(40, 5),
			rsx! { <p>"Hello "<em>"world"</em>"!"</p> },
		)
		.xpect_eq("Hello world!");
	}

	#[beet_core::test]
	fn paragraph_wraps_at_content_width() {
		render(UVec2::new(9, 5), rsx! { <p>"one two three four"</p> })
			.xpect_eq("one two\nthree\nfour");
	}

	#[beet_core::test]
	fn preformatted_preserves_newlines_and_spaces() {
		render(
			UVec2::new(20, 5),
			rsx! { <pre>"fn  main()\n    body"</pre> },
		)
		.xpect_eq("fn  main()\n    body");
	}

	#[beet_core::test]
	fn normal_paragraph_collapses_newlines() {
		// outside <pre>, an embedded newline collapses to a space in the flow
		render(UVec2::new(40, 5), rsx! { <p>"alpha\nbeta"</p> })
			.xpect_eq("alpha beta");
	}

	#[beet_core::test]
	fn paragraph_tail_survives_narrow_column() {
		use crate::prelude::style::*;
		// a paragraph laid out in a grow column narrower than its natural width
		// wraps into more rows than measured at the viewport width; its reserved
		// height must follow the assigned width so the tail is not clipped.
		let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
		let out = FlexBuffer::render_oneshot_plain(
			40,
			(LayoutStyle::flex_row(), children![
				(rsx! { "SIDEBARWIDTH" }, LayoutStyle::default()),
				(LayoutStyle::default().with_flex_grow(1.), children![
					rsx! { <p>{text}</p> }
				],),
			]),
		);
		// every word, including the last, makes it into the flowed column
		out.as_str().xpect_contains("alpha").xpect_contains("kappa");
	}

	#[beet_core::test]
	fn unfilled_inline_slot_keeps_flow_inline() {
		// a trailing `{Option::None}` lowers to an empty placeholder node; it must
		// not break the paragraph's inline formatting context onto separate lines.
		let trailing: Option<_> = None::<&str>.map(|ancestor: &str| {
			rsx! { " more "<a href="/x">{ancestor}</a> }
		});
		FlexBuffer::render_oneshot_plain(
			40,
			rsx! { <p>"Route "<a href="/">"/"</a>" not found."{trailing}</p> },
		)
		.lines()
		.map(|line| line.trim_end())
		.filter(|line| !line.trim().is_empty())
		.collect::<Vec<_>>()
		.xpect_eq(vec!["Route / not found."]);
	}

	#[beet_core::test]
	fn nested_emphasis_combines_bold_and_italic() {
		// `<em><strong>` must resolve to both italic and bold via the
		// independently-inheriting font-style and font-weight cascades.
		Buffer::render_oneshot_sized(
			UVec2::new(40, 3),
			rsx! { <p><em><strong>"x"</strong></em></p> },
		)
		.xpect_contains("\x1b[1m")
		.xpect_contains("\x1b[3m");
	}
}
