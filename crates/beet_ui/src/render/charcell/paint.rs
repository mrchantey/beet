use super::*;
use crate::style::BoxStyle;
use crate::style::ScrollbarWidth;
use crate::style::VisualStyle;

use crate::view::*;
use beet_core::prelude::*;
use bevy::ecs::component::Mutable;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// ECS system: paint all nodes in each [`DoubleBuffer`] tree.
///
/// Traverses each tree pre-order. Each node fills its background (if set),
/// draws its border, then paints text. Pre-order ensures parents fill first so
/// children naturally overlay their margin area without any parent lookup.
///
/// Nodes inside an inline formatting context are painted by their
/// container, so the whole subtree below an IFC owner is skipped here.
///
/// Each node carries a [`PaintContext`]: a clip (an overflow container narrows
/// its descendants to its scrollport) and a scroll translation (a scroll
/// container shifts its descendants by `-offset`). Both flow top-down.
pub(crate) fn paint_nodes<B: Component<Mutability = Mutable> + AsBuffer>(
	mut roots: Populated<(Entity, &mut B)>,
	surfaces: SurfaceContexts,
	charcell: LayoutNodeQuery,
	tree: LayoutTree,
	graphics: GraphicsQuery,
) -> Result {
	for (root, mut buffer) in roots.iter_mut() {
		let Some(surface) = surfaces.get(root) else {
			continue;
		};
		let ordered = tree.pre_order(root);

		// resolve the clip + scroll translation for every node (parent-aware).
		let contexts =
			resolve_contexts(root, &ordered, &charcell, &tree, surface);

		// full reset may become a problematic pattern if we want to do
		// partial paints
		buffer.reset();

		// paint in CSS stacking order (z-index + positioning + scroll
		// containers), not raw tree order, so positioned/overlapping content
		// layers correctly, skipping what an inline flow's owner paints and
		// every `display: none` subtree (eg a collapsed `<details>` body).
		for entity in paint_order(root, &charcell, &tree) {
			let Ok(node) = charcell.unresolved_node(entity) else {
				continue;
			};
			let cx = contexts.get(&entity).copied().unwrap_or_default();
			paint_node(&node, &charcell, surface, &mut *buffer, cx)?;
			if let Some(content) = node.view_content() {
				paint_view_content(
					&node,
					content,
					&charcell,
					surface,
					&mut *buffer,
					cx,
					graphics.supports(root),
				);
			}
		}
	}
	Ok(())
}

fn paint_node(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	surface: SurfaceContext,
	buffer: &mut impl AsBuffer,
	cx: PaintContext,
) -> Result {
	let clip = cx.clip;
	let box_model = BoxModel::from_node(node, surface);
	// the node's box is painted at its laid-out rect shifted by the accumulated
	// ancestor scroll translation.
	let layout_rect = translate_rect(node.layout_rect(), cx.offset);
	let border_rect = box_model.border_rect(layout_rect);
	let inner_rect = box_model.inner_rect(layout_rect);
	let content_rect = box_model.content_rect(layout_rect);

	// 1. Fill inner rect with background only when the node has a background color.
	//    Skipping transparent nodes keeps "empty" rows as Cell::BLANK so
	//    trim_lines can strip trailing blank rows correctly.
	if node.visual_style().background.is_some()
		&& inner_rect.width() > 0
		&& inner_rect.height() > 0
	{
		buffer.fill_rect(
			inner_rect,
			Cell::new(" ", node.visual_style().clone(), node.entity),
			clip,
		);
	}

	// 2. Draw any present border sides
	if box_model.border.any() {
		draw_border(&mut *buffer, border_rect, box_model.border, node, clip);
	}
	draw_outline(&mut *buffer, border_rect, &box_model, node, clip);

	// 3. Paint content: flow inline descendants if this owns an inline
	//    formatting context, otherwise paint this node's own text (a no-op
	//    when it has no value). A scroll container's own inline/text content
	//    scrolls with it, so shift the content rect by its scroll offset (child
	//    entities are already shifted via the descendant context).
	let content_rect = translate_rect(content_rect, -node.scroll_offset());
	if node.kitty_image().is_some() {
		// reserve the raster's box with entity-carrying spaces: the picture is
		// drawn over them by `place_kitty_images`, and the cells keep the
		// hit-test (eg the image hyperlink) working.
		buffer.fill_rect(
			content_rect,
			Cell::new(" ", node.visual_style().clone(), node.entity),
			clip,
		);
	} else if node.view_content().is_some() {
		// painted after the box, by `paint_view_content`
	} else if let Some(drawing) = node.cell_drawing() {
		for (position, cell) in &drawing.cells {
			buffer.set_composite_clipped(
				content_rect.min + position.as_ivec2(),
				cell.clone(),
				clip,
			);
		}
	} else if establishes_inline_flow(node, query) {
		paint_inline_flow(node, query, content_rect, &mut *buffer, clip);
	} else {
		paint_text(node, content_rect, surface, &mut *buffer, clip)?;
	}

	// 4. A scroll container paints its track/thumb in the reserved gutter, fixed
	//    to the container (not scrolled with the content). The shared geometry
	//    (read here and by the mouse hit-test) is derived from the screen offset.
	if node.is_scroll_container() {
		paint_scrollbar(&mut *buffer, node, query, surface, cx.offset, cx.clip);
	}

	Ok(())
}

/// Paint what a view's subject gives over the view's box: its cells, or for
/// pixels the box a terminal with `graphics` draws the frame over
/// (`place_kitty_images`), and on any other a line saying what is there.
fn paint_view_content(
	node: &LayoutNode,
	content: ViewContent,
	query: &LayoutNodeQuery,
	surface: SurfaceContext,
	buffer: &mut impl AsBuffer,
	cx: PaintContext,
	graphics: bool,
) {
	let place = ContentPlace::new(node, query, surface, cx);
	let style = node.visual_style();
	match content {
		ViewContent::Cells(grid) => {
			for (position, cell) in grid.painted(node.entity, style.clone()) {
				let pos = place.origin + position.as_ivec2();
				// the cursor of the program shown is the user's own while the
				// view has their keys
				let beneath = (node.is_focused()
					&& grid.cursor() == Some(position))
				.then(|| {
					let mut beneath = cell.clone();
					core::mem::swap(
						&mut beneath.style.foreground,
						&mut beneath.style.background,
					);
					beneath
				});
				buffer.set_composite_clipped(pos, cell, place.clip);
				if let Some(beneath) = beneath {
					buffer.mark_caret(pos, beneath, place.clip);
				}
			}
		}
		ViewContent::Pixels(_) if graphics => {
			let size = node.view_content_size(surface).unwrap_or_default();
			buffer.fill_rect(
				content_rect_at(place.origin, size),
				Cell::new(" ", style.clone(), node.entity),
				place.clip,
			);
		}
		ViewContent::Pixels(frame) => {
			let UVec2 { x, y } = frame.size();
			let label = query
				.label(node.entity)
				.map(|label| format!(" {label}"))
				.unwrap_or_default();
			buffer.write_text(
				place.origin,
				&format!("[pixels]:{label} {x}x{y}"),
				style.clone(),
				node.entity,
				place.clip,
			);
		}
	}
}

/// Mark the outline of a node, ie the focus ring, on its own edge cells: `[`
/// and `]` in the padding either side of its first line. The nearest cell
/// outside the box is another element's text, so unlike a pixel surface's
/// ring nothing is drawn there, and a node with no room keeps its content.
/// A bordered node's brackets sit inside its border.
fn draw_outline(
	buffer: &mut impl AsBuffer,
	border_rect: IRect,
	box_model: &BoxModel,
	node: &LayoutNode,
	clip: Clip,
) {
	let Some(outline) = node
		.box_style()
		.map(|style| style.outline)
		.filter(|outline| outline.width != crate::style::Length::DEFAULT)
	else {
		return;
	};
	let padding = box_model.padding;
	if padding.min.x == 0 || padding.max.x == 0 {
		return;
	}
	let border = box_model.border.inset();
	let row = border_rect.min.y + (border.min.y + padding.min.y) as i32;
	let left = border_rect.min.x + border.min.x as i32;
	let right = border_rect.max.x - 1 - border.max.x as i32;
	if left >= right || row >= border_rect.max.y {
		return;
	}
	// an outline the color of the fill it now sits on reads in the text's
	let visual = node.visual_style();
	let style = VisualStyle {
		foreground: outline
			.color
			.filter(|color| Some(*color) != visual.background)
			.or(visual.foreground),
		background: visual.background,
		..default()
	};
	for (column, glyph) in [(left, "["), (right, "]")] {
		buffer.set_composite_clipped(
			IVec2::new(column, row),
			Cell::new(glyph, style.clone(), node.entity),
			clip,
		);
	}
}

/// Draw the present border sides inside `rect` using box-drawing characters.
///
/// A full box (all four sides) is drawn with corners; otherwise each present
/// side is drawn as a straight edge, so a lone right border becomes a vertical
/// divider and a lone bottom border an underline. Per-side colors come from
/// [`BoxStyle`]. No-ops when the rect is too small (width or height < 2).
pub(super) fn draw_border(
	buffer: &mut impl AsBuffer,
	rect: IRect,
	sides: BorderSides,
	node: &LayoutNode,
	clip: Clip,
) {
	let box_style = node.box_style();
	let entity = node.entity;

	let width = rect.width();
	let height = rect.height();

	if width < 2 || height < 2 {
		return; // too small for a border
	}

	// Borders sit on the node's own background (CSS border-box), so an app bar's
	// bottom divider or a card's edge reads in that element's color rather than
	// the page beneath. A node with no background of its own leaves this `None`,
	// composing the border over whatever fill already sits beneath it.
	let border_bg = node.visual_style().background;
	let top_style = side_style(box_style.and_then(|b| b.border_top), border_bg);
	let bottom_style =
		side_style(box_style.and_then(|b| b.border_bottom), border_bg);
	let left_style =
		side_style(box_style.and_then(|b| b.border_left), border_bg);
	let right_style =
		side_style(box_style.and_then(|b| b.border_right), border_bg);

	let (left, right) = (rect.min.x, rect.max.x - 1);
	let (top, bottom) = (rect.min.y, rect.max.y - 1);

	// per-side border weight: a thick rule (eg the blockquote callout's left
	// border) draws with the heavy box-drawing glyphs so the weight reads in the
	// terminal, where a border is otherwise a single light cell.
	let heavy = |width: fn(&BoxStyle) -> crate::style::Length| {
		box_style.map(|b| is_heavy(width(b))).unwrap_or(false)
	};
	let (heavy_top, heavy_bottom, heavy_left, heavy_right) = (
		heavy(|b| b.border.top),
		heavy(|b| b.border.bottom),
		heavy(|b| b.border.left),
		heavy(|b| b.border.right),
	);

	// a corner joins two sides; it reads heavy only when both meeting sides do.
	let corner = |a, b, heavy_glyph, light_glyph| {
		if a && b { heavy_glyph } else { light_glyph }
	};

	if sides.all() {
		// full box: corners join the sides
		buffer.set_composite_clipped(
			rect.min,
			Cell::new(
				corner(heavy_top, heavy_left, "┏", "┌"),
				top_style.clone(),
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(right, top),
			Cell::new(
				corner(heavy_top, heavy_right, "┓", "┐"),
				top_style.clone(),
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(left, bottom),
			Cell::new(
				corner(heavy_bottom, heavy_left, "┗", "└"),
				bottom_style.clone(),
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(right, bottom),
			Cell::new(
				corner(heavy_bottom, heavy_right, "┛", "┘"),
				bottom_style.clone(),
				entity,
			),
			clip,
		);
	}

	// horizontal edges span the full width (corners overwrite the ends above)
	if sides.top > 0 {
		let glyph = if heavy_top { "━" } else { "─" };
		for x in left..=right {
			buffer.set_composite_clipped(
				IVec2::new(x, top),
				Cell::new(glyph, top_style.clone(), entity),
				clip,
			);
		}
	}
	if sides.bottom > 0 {
		let glyph = if heavy_bottom { "━" } else { "─" };
		for x in left..=right {
			buffer.set_composite_clipped(
				IVec2::new(x, bottom),
				Cell::new(glyph, bottom_style.clone(), entity),
				clip,
			);
		}
	}
	// vertical edges span the full height
	if sides.left > 0 {
		let glyph = if heavy_left { "┃" } else { "│" };
		for y in top..=bottom {
			buffer.set_composite_clipped(
				IVec2::new(left, y),
				Cell::new(glyph, left_style.clone(), entity),
				clip,
			);
		}
	}
	if sides.right > 0 {
		let glyph = if heavy_right { "┃" } else { "│" };
		for y in top..=bottom {
			buffer.set_composite_clipped(
				IVec2::new(right, y),
				Cell::new(glyph, right_style.clone(), entity),
				clip,
			);
		}
	}

	if sides.all() {
		// re-draw corners so they sit on top of the straight edges
		buffer.set_composite_clipped(
			rect.min,
			Cell::new(
				corner(heavy_top, heavy_left, "┏", "┌"),
				top_style.clone(),
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(right, top),
			Cell::new(
				corner(heavy_top, heavy_right, "┓", "┐"),
				top_style,
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(left, bottom),
			Cell::new(
				corner(heavy_bottom, heavy_left, "┗", "└"),
				bottom_style.clone(),
				entity,
			),
			clip,
		);
		buffer.set_composite_clipped(
			IVec2::new(right, bottom),
			Cell::new(
				corner(heavy_bottom, heavy_right, "┛", "┘"),
				bottom_style,
				entity,
			),
			clip,
		);
	}
}

/// Default vertical track/thumb glyphs (`scrollbar-width: auto`).
const V_TRACK: &str = "│";

const V_THUMB: &str = "█";

/// Default horizontal track/thumb glyphs.
const H_TRACK: &str = "─";

const H_THUMB: &str = "█";

/// Lighter glyphs for `scrollbar-width: thin`.
const V_TRACK_THIN: &str = "┊";

const V_THUMB_THIN: &str = "▐";

const H_TRACK_THIN: &str = "┄";

const H_THUMB_THIN: &str = "▄";

/// Paint the track and thumb for a scroll container into its reserved gutter,
/// styled by the resolved [`ScrollbarStyle`].
///
/// Reads the shared [`scrollbar_geometry`] so the painted bar matches exactly
/// what the mouse hit-test acts on. Thumb/track colors come from
/// `scrollbar-color`, the glyph weight from `scrollbar-width` (`thin` lighter).
pub(super) fn paint_scrollbar(
	buffer: &mut impl AsBuffer,
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	surface: SurfaceContext,
	screen_offset: IVec2,
	clip: Clip,
) {
	let Some(geometry) =
		scrollbar_geometry(node, query, surface, screen_offset)
	else {
		return;
	};
	let entity = node.entity;
	let style = node.scrollbar_style();
	let thin = matches!(style.width, ScrollbarWidth::Thin);
	if let Some(bar) = geometry.vertical {
		let track_glyph = if thin { V_TRACK_THIN } else { V_TRACK };
		let thumb_glyph = if thin { V_THUMB_THIN } else { V_THUMB };
		paint_bar(buffer, entity, bar.track_len, clip, |row| {
			let along = bar.track_start + row as i32;
			let glyph = if along >= bar.thumb_start
				&& along < bar.thumb_start + bar.thumb_len as i32
			{
				(thumb_glyph, style.thumb)
			} else {
				(track_glyph, style.track)
			};
			(IVec2::new(bar.line, along), glyph)
		});
	}
	if let Some(bar) = geometry.horizontal {
		let track_glyph = if thin { H_TRACK_THIN } else { H_TRACK };
		let thumb_glyph = if thin { H_THUMB_THIN } else { H_THUMB };
		paint_bar(buffer, entity, bar.track_len, clip, |col| {
			let along = bar.track_start + col as i32;
			let glyph = if along >= bar.thumb_start
				&& along < bar.thumb_start + bar.thumb_len as i32
			{
				(thumb_glyph, style.thumb)
			} else {
				(track_glyph, style.track)
			};
			(IVec2::new(along, bar.line), glyph)
		});
	}
	// the corner cell where both bars meet stays blank (the browser's empty
	// scrollbar corner).
}

/// Paint a single scrollbar axis: for each of `track_len` cells call `cell` to
/// get its position and `(glyph, color)`, writing it through `clip`.
fn paint_bar(
	buffer: &mut impl AsBuffer,
	entity: Entity,
	track_len: u32,
	clip: Clip,
	cell: impl Fn(u32) -> (IVec2, (&'static str, Option<Color>)),
) {
	for i in 0..track_len {
		let (pos, (glyph, color)) = cell(i);
		let style = VisualStyle {
			foreground: color,
			..default()
		};
		buffer.set_composite_clipped(
			pos,
			Cell::new(glyph, style, entity),
			clip,
		);
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;
	use crate::style::*;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	/// Render a `<div class="container">` wrapping a 5-line `<pre>` into a sized
	/// buffer, with a rule set giving `.container` a 2-row height and the given
	/// overflow. Overflow is driven through the rule set (not a hand-attached
	/// `LayoutStyle`) because that is how a page authors it, and resolution would
	/// otherwise overwrite a hand-attached style.
	fn overflow_frame(overflow: Overflow, extra: Vec<Rule>) -> String {
		let mut world = CharcellPlugin::world();
		let mut rules = vec![
			Rule::class("container")
				.with_value(style::properties::Height, Length::Rem(2.))
				.with_value(style::properties::OverflowXProp, overflow)
				.with_value(style::properties::OverflowYProp, overflow),
		];
		rules.extend(extra);
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(rules);
		// the container is wrapped so it is not the root (the root always fills the
		// viewport, ignoring its own height); as a child its height: 2 constrains
		// its rect, giving a real 2-row scrollport to clip against.
		let entity = world
			.spawn((
				Buffer::new(UVec2::new(20, 8)).into_double_buffer(),
				rsx! {
					<div>
						<div class="container">
							<pre>"l1\nl2\nl3\nl4\nl5"</pre>
						</div>
					</div>
				},
			))
			.id();
		world.run_schedule(PostParseTree);
		world
			.entity_mut(entity)
			.take::<DoubleBuffer>()
			.unwrap()
			.into_buffer()
			.render_plain()
			.trim_lines()
	}

	/// `overflow: hidden` clips descendants to the container's padding box, so a
	/// 5-line paragraph in a 2-row container shows only the first 2 lines.
	#[beet_core::test]
	fn overflow_hidden_clips_to_padding_box() {
		let out = overflow_frame(Overflow::Hidden, vec![]);
		out.as_str().xpect_contains("l1").xpect_contains("l2");
		out.as_str().xnot().xpect_contains("l3");
		out.lines().count().xpect_eq(2);
	}

	/// `overflow: visible` (default) keeps today's behavior: nothing is clipped,
	/// all 5 lines paint past the 2-row box.
	#[beet_core::test]
	fn overflow_visible_does_not_clip() {
		let out = overflow_frame(Overflow::Visible, vec![]);
		out.as_str()
			.xpect_contains("l1")
			.xpect_contains("l3")
			.xpect_contains("l5");
		out.lines().count().xpect_eq(5);
	}

	/// A bordered overflow container clips at the padding box, so the border
	/// itself (outside the clip) stays visible while inner content is cut.
	#[beet_core::test]
	fn overflow_hidden_keeps_border() {
		let out = overflow_frame(Overflow::Hidden, vec![
			Rule::class("container")
				.with_value(style::properties::BorderWidth, Length::Px(1.)),
		]);
		// the top border (and its corners) survive the clip at the padding box
		out.as_str().xpect_contains("┌").xpect_contains("┐");
		// content past the clipped 2-row box is gone
		out.xnot().xpect_contains("l5");
	}
}
