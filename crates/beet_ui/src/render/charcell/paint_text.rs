//! Text in a terminal's cells: a node's own text and caret, an inline
//! flow's runs, and the block font's large glyphs.
use super::*;
use crate::style::DecorationLine;
use crate::style::FontWeight;
use crate::style::TextAlign;
use crate::style::VisualStyle;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// Paint text into the buffer from a [`LayoutNode`].
///
/// Sets the lines of the node's [`own_text`]; a no-op when it has none.
///
/// A focused text field also paints its caret ([`paint_caret`]).
pub(super) fn paint_text(
	node: &LayoutNode,
	content_rect: IRect,
	surface: SurfaceContext,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) -> Result {
	let mut visual = node.visual_style().clone();
	let Some((setting, lines)) = place_own_text(node, content_rect, surface)
	else {
		// nothing typed: what is asked for, and the caret, in the cell
		// [`measure_text`] reserves
		paint_hint(node, content_rect, &visual, buffer, clip);
		paint_caret(node, content_rect, surface, &visual, buffer, clip);
		return Ok(());
	};
	let entity = node.entity;
	// font-size scaling: the block font paints its own multi-row glyphs and
	// returns; fullwidth falls through to the normal path, where its glyphs lay
	// out as wide characters. Both scaled paths hardcode bold — thin wide
	// glyphs read spindly — rather than leaving weight to the cascade.
	match setting.font_scale {
		FontScale::Block => {
			paint_block_text(
				&own_text(node).unwrap_or_default(),
				content_rect,
				&visual,
				visual.text_align,
				entity,
				buffer,
				clip,
			);
			return Ok(());
		}
		FontScale::Wide => {
			visual.font_weight = FontWeight::Bold;
			// an underline (eg a wide link) reads poorly under fullwidth glyphs, so
			// drop the decoration at this scale; the link color and hover remain.
			visual.decoration_line = DecorationLine::DEFAULT;
		}
		FontScale::Normal => {}
	}
	// a marker-only leaf can still carry a link (eg an `<iframe>`/`<img>` collapsed
	// to its title/alt text); wrap its painted cells in the OSC-8 link, matching
	// the inline flow.
	let link = node.hyperlink();
	// a text decoration (eg the iframe link's underline) must underline only the
	// glyphs, not the row-filling padding, so the line is painted in two passes:
	// the full aligned line with the decoration stripped, then the glyphs alone
	// with the decoration. Skipped (single pass) when there's nothing to decorate.
	let decorated = visual.decoration_line != DecorationLine::DEFAULT;
	let undecorated =
		visual.clone().with_decoration_line(DecorationLine::DEFAULT);
	let width = content_rect.width().max(0) as u32;
	for (rect, line) in &lines {
		let IVec2 { x, y } = rect.min;
		let aligned = align_line(line, width, visual.text_align);
		let origin = IVec2::new(content_rect.min.x, y);
		// the glyph columns this row actually paints, used by both the decorated
		// overlay and the OSC-8 link so neither bleeds into the padding.
		let glyphs = truncate_to_width(line, width as usize);
		let glyph_width = text_ext::display_width(glyphs) as u32;
		if decorated {
			buffer.write_text(
				origin,
				&aligned,
				undecorated.clone(),
				entity,
				clip,
			);
			buffer.write_text(
				IVec2::new(x, y),
				glyphs,
				visual.clone(),
				entity,
				clip,
			);
		} else {
			buffer.write_text(origin, &aligned, visual.clone(), entity, clip);
		}
		// the link covers only the painted glyph columns, not the row-filling
		// padding, so the terminal's hyperlink underline ends at the text.
		if let Some(link) = link {
			let start = x.max(0) as u32;
			for col in start..start + glyph_width {
				buffer.set_link(UVec2::new(col, y.max(0) as u32), link);
			}
		}
	}
	// painted last, so the caret is never overwritten by its own line
	paint_caret(node, content_rect, surface, &visual, buffer, clip);
	Ok(())
}

/// Paints what an empty text field asks for ([`LayoutNode::hint`]) on its first
/// row, dimmed from the `visual` of its text, as a browser does.
fn paint_hint(
	node: &LayoutNode,
	content_rect: IRect,
	visual: &VisualStyle,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) {
	let Some(hint) = node.hint() else {
		return;
	};
	if content_rect.height() < 1 {
		return;
	}
	let pos = content_rect.min;
	let beneath = visual.background.or_else(|| background_at(pos, buffer));
	let mut style = visual.clone();
	style.foreground = style.foreground.map(|color| match beneath {
		Some(beneath) => color.mix(&beneath, LayoutNode::HINT_FADE),
		// a terminal dims a color more than half clear
		None => color.with_alpha(1. - LayoutNode::HINT_FADE),
	});
	let width = content_rect.width().max(0) as usize;
	let text = truncate_to_width(hint, width);
	buffer.write_text(pos, text, style, node.entity, clip);
}

/// The color drawn at `pos`, if any is.
fn background_at(pos: IVec2, buffer: &impl AsBuffer) -> Option<Color> {
	buffer
		.get(pos.max(IVec2::ZERO).as_uvec2())?
		.style
		.background
}

/// Paints where the next letter typed in a focused text field `node` lands, in
/// the `visual` of its text: a [`CARET`] past the last letter, else the letter
/// it goes before as a terminal's own block cursor shows it ([`under_caret`]),
/// so the caret takes no column of the text.
fn paint_caret(
	node: &LayoutNode,
	content_rect: IRect,
	surface: SurfaceContext,
	visual: &VisualStyle,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) {
	let Some(PlacedCaret { rect, at_end }) =
		place_caret(node, content_rect, surface)
	else {
		return;
	};
	let pos = rect.min;
	// below what a box of fewer rows than its text shows
	if pos.x >= content_rect.max.x || pos.y >= content_rect.max.y {
		return;
	}
	// the glyph already painted there, as a run of spaces paints as one
	let Some(beneath) = clip.cell(pos).and_then(|pos| buffer.get(pos).cloned())
	else {
		return;
	};
	match at_end && node.hint().is_none() {
		true => {
			buffer.write_text(pos, CARET, visual.clone(), node.entity, clip)
		}
		false => {
			let letter = beneath.symbol.clone().unwrap_or_else(|| " ".into());
			let style = under_caret(visual, pos, buffer);
			buffer.write_text(pos, &letter, style, node.entity, clip);
		}
	}
	buffer.mark_caret(pos, beneath, clip);
}

/// The `style` of the letter at `pos` with a caret before it: its color and the
/// one beneath it swapped, or underlined where either is the terminal's own,
/// which no cell can name.
fn under_caret(
	style: &VisualStyle,
	pos: IVec2,
	buffer: &impl AsBuffer,
) -> VisualStyle {
	let beneath = style.background.or_else(|| background_at(pos, buffer));
	match (style.foreground, beneath) {
		(Some(foreground), Some(background)) => style
			.clone()
			.with_foreground(background)
			.with_background(foreground),
		_ => style
			.clone()
			.with_decoration_line(DecorationLine::underline()),
	}
}

/// Paint an inline formatting context into `content_rect`, flowing the
/// container's descendant runs into wrapped, aligned lines.
pub(super) fn paint_inline_flow(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	content_rect: IRect,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) {
	let mut runs = collect_inline_runs(node, query);
	// font-size scaling mirrors `measure_inline_flow`: paint the context as one
	// block-font run above 2em, or remap every run to fullwidth above 1em.
	match FontScale::of_style(node.visual_style()) {
		FontScale::Block => {
			let visual = node.visual_style();
			paint_block_text(
				&inline_text(&runs),
				content_rect,
				visual,
				visual.text_align,
				node.entity,
				buffer,
				clip,
			);
			return;
		}
		FontScale::Wide => widen_runs(&mut runs),
		FontScale::Normal => {}
	}
	let width = content_rect.width().max(0) as u32;
	let lines = flow_inline(&runs, width, InlineWrap::of(node));
	let align = node.visual_style().text_align;

	for (row, line) in lines.iter().enumerate() {
		let y = content_rect.min.y + row as i32;
		if y >= content_rect.max.y {
			break;
		}
		let mut x = content_rect.min.x
			+ align_offset(line_width(line), width, align) as i32;
		for span in line {
			if x >= content_rect.max.x {
				break;
			}
			let avail = (content_rect.max.x - x).max(0) as usize;
			let text = truncate_to_width(&span.text, avail);
			let pos = IVec2::new(x, y);
			let cell_at = |buffer: &_| {
				clip.cell(pos)
					.and_then(|pos| AsBuffer::get(buffer, pos).cloned())
			};
			let before = cell_at(&*buffer);
			buffer.write_text(pos, text, span.style.clone(), span.entity, clip);
			if span.is_under_caret {
				let beneath = match text == CARET {
					true => before,
					false => {
						let letter = cell_at(&*buffer);
						let style = under_caret(&span.style, pos, buffer);
						buffer.write_text(pos, text, style, span.entity, clip);
						letter
					}
				};
				if let Some(beneath) = beneath {
					buffer.mark_caret(pos, beneath, clip);
				}
			}
			let span_width = text_ext::display_width(text) as i32;
			// wrap the painted columns in this run's OSC-8 link (stdout only)
			if let Some(link) = &span.link {
				for col in x.max(0)..(x + span_width).max(0) {
					buffer.set_link(
						UVec2::new(col as u32, y.max(0) as u32),
						link,
					);
				}
			}
			x += span_width;
		}
	}
}

/// Paint `text` in the block font into `content_rect`, wrapping to its width and
/// aligning each line. Uppercase letters use the double-pipe variant. Always
/// paints bold (see the module docs).
pub(super) fn paint_block_text(
	text: &str,
	content_rect: IRect,
	style: &VisualStyle,
	align: TextAlign,
	entity: Entity,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) {
	if text.trim().is_empty() {
		return;
	}
	// wide glyphs are always bold, thin box-drawing strokes read spindly
	let style = &style.clone().bold();
	let font = block_font();
	let width = content_rect.width().max(0) as u32;
	let lines = block_wrap(font, text, width);
	let stride = block_line_stride(font) as i32;
	let mut y = content_rect.min.y;
	for line in &lines {
		if y >= content_rect.max.y {
			break;
		}
		let mut x = content_rect.min.x
			+ align_offset(font.line_width(line), width, align) as i32;
		for ch in line.chars() {
			paint_glyph(
				font,
				ch,
				IVec2::new(x, y),
				style,
				entity,
				buffer,
				clip,
			);
			x += font.advance(ch) as i32;
		}
		y += stride;
	}
}

/// Paint one block glyph at `origin`. A space advances only; a missing glyph
/// falls back to its fullwidth twin on the middle row.
fn paint_glyph(
	font: &BlockFont,
	ch: char,
	origin: IVec2,
	style: &VisualStyle,
	entity: Entity,
	buffer: &mut impl AsBuffer,
	clip: Clip,
) {
	if ch == ' ' {
		return;
	}
	let Some(glyph) = font.glyph(ch) else {
		// no glyph: drop the fullwidth twin on the middle row so nothing is lost
		let mid = origin.y + (font.height as i32) / 2;
		buffer.write_text(
			IVec2::new(origin.x, mid),
			&fullwidth_char(ch).to_string(),
			style.clone(),
			entity,
			clip,
		);
		return;
	};
	let double = ch.is_ascii_uppercase();
	for (row, line) in glyph.rows.iter().enumerate() {
		let cased: String = if double {
			line.chars().map(to_double_pipe).collect()
		} else {
			line.to_string()
		};
		buffer.write_text(
			IVec2::new(origin.x, origin.y + row as i32),
			&cased,
			style.clone(),
			entity,
			clip,
		);
	}
}
