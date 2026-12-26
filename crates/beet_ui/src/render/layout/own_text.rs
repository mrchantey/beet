use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// A leaf's own text: its generated marker (eg the `<hr>` rule or a `<select>`'s
/// label), which stands in for a value that is submission state rather than
/// display text, else its value, `None` for a node with neither.
pub(crate) fn own_text(node: &CharcellNodeData) -> Option<String> {
	node.marker()
		.map(str::to_string)
		.or_else(|| node.value().map(|value| value.to_string()))
}

/// The lines of a leaf's [`own_text`], each beside the rectangle it sets in
/// within `content_rect`, what a paint sets and a press on it lands on. A
/// terminal's stop at the bottom of the box, and the block font's multi-row
/// glyphs are its owner's to paint and take no lines here.
pub(crate) fn place_own_text(
	node: &CharcellNodeData,
	content_rect: IRect,
	surface: SurfaceContext,
) -> Option<(TextSetting, Vec<(IRect, String)>)> {
	let text = own_text(node)?;
	let visual = node.visual_style();
	let setting = TextSetting::of(visual, surface);
	let space = match setting.font_scale {
		FontScale::Block => return Some((setting, Vec::new())),
		FontScale::Wide => FULLWIDTH_SPACE,
		FontScale::Normal => ' ',
	};
	let text = match setting.font_scale {
		FontScale::Wide => to_fullwidth(&text),
		_ => text,
	};
	let columns = setting.columns(content_rect.width().max(0) as u32);
	let cell = setting.extent(UVec2::ONE).as_ivec2();
	let lines = word_wrap(&text, columns, space)
		.into_iter()
		.enumerate()
		.map(|(row, line)| {
			let width = text_ext::display_width(&line) as u32;
			let offset = align_offset(width, columns, visual.text_align);
			let origin = content_rect.min
				+ IVec2::new(offset as i32 * cell.x, row as i32 * cell.y);
			let extent = IVec2::new(width as i32 * cell.x, cell.y);
			(IRect::from_corners(origin, origin + extent), line)
		})
		.take_while(|(rect, _)| match setting.measure {
			TextMeasure::Cells => rect.min.y < content_rect.max.y,
			_ => true,
		})
		.collect();
	Some((setting, lines))
}
