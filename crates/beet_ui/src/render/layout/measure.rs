//! Measure phase: compute [`IntrinsicSize`] bottom-up (post-order).
//!
//! Each node answers: *"If I had infinite space, how big would I want to be?"*
use super::*;
use crate::style::Direction;
use crate::style::Display;
use crate::style::FlexWrap;
use beet_core::prelude::*;
use bevy::math::UVec2;
use bevy::math::Vec2;

/// The node's preferred size before parent constraints apply.
///
/// Written by the measure phase, read by the layout phase.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct IntrinsicSize(pub UVec2);

/// The width to height a replaced box keeps where it sets no `width` or
/// `height`, ie an `<svg>` its surface draws itself, sized by its view. It
/// fills its column as a block and takes its height from the aspect.
#[derive(Component, Copy, Clone, Debug, PartialEq, Reflect)]
#[reflect(Component)]
pub struct IntrinsicAspect(pub Vec2);

impl IntrinsicAspect {
	/// The box a replaced element takes, its explicit `width` and `height`
	/// where set and its aspect fitting the rest within `available` width.
	pub fn size(
		&self,
		width: Option<u32>,
		height: Option<u32>,
		available: u32,
	) -> UVec2 {
		let ratio = match self.0.x > 0. {
			true => self.0.y / self.0.x,
			false => 0.,
		};
		match (width, height) {
			(Some(width), Some(height)) => UVec2::new(width, height),
			(Some(width), None) => {
				UVec2::new(width, ops::round(width as f32 * ratio) as u32)
			}
			(None, Some(height)) if ratio > 0. => {
				UVec2::new(ops::round(height as f32 / ratio) as u32, height)
			}
			(None, height) => {
				let height = height
					.unwrap_or(ops::round(available as f32 * ratio) as u32);
				UVec2::new(available, height)
			}
		}
	}
}

/// ECS system: compute [`IntrinsicSize`] for all nodes bottom-up.
pub(crate) fn measure_nodes(
	mut params: ParamSet<(CharcellQuery, Query<&mut IntrinsicSize>)>,
	tree: CharcellTree,
	surfaces: SurfaceContexts,
) -> Result {
	for (root, surface) in surfaces.iter() {
		let ordered = tree.post_order(root);
		let mut sizes = HashMap::<Entity, UVec2>::new();

		// Read phase: use CharcellQuery to measure each node bottom-up
		{
			let charcell = params.p0();
			for &entity in &ordered {
				let Ok(node) = charcell.unresolved_node(entity) else {
					continue;
				};
				let size = measure_node(&node, &charcell, surface, &sizes)?;
				sizes.insert(entity, size);
			}
		}

		// Write phase: flush computed sizes to ECS components
		for (entity, size) in sizes {
			if let Ok(mut intrinsic) = params.p1().get_mut(entity) {
				intrinsic.set_if_neq(IntrinsicSize(size));
			}
		}
	}
	Ok(())
}

/// Compute a single node's intrinsic size.
///
/// Uses the surface's extent as the unconstrained available space.
pub(crate) fn measure_node(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
	sizes: &HashMap<Entity, UVec2>,
) -> Result<UVec2> {
	let box_model = BoxModel::from_node(node, surface);
	let overhead = box_model.overhead();
	let content_available = UVec2::new(
		surface.size.x.saturating_sub(overhead.x),
		surface.size.y.saturating_sub(overhead.y),
	);
	let content_size = match node.layout_style().display {
		// a bare text leaf inherits its ancestor's display (eg `flex` inside a
		// flex footer): measure it as the text run it is, never as a container
		_ if node.is_text_leaf() => {
			measure_text(node, content_available.x, surface)
		}
		// a view is as large as what its subject gives, held to the screen
		// since it clips or scrolls the rest, however it lays out its own
		// children while its subject is gone
		_ if let Some(size) = node.view_content_size(surface) => {
			UVec2::new(size.x.min(content_available.x), size.y)
		}
		Display::Flex => {
			measure_flex(node, query, sizes, content_available, surface)?
		}
		Display::Grid => measure_grid(node, query, content_available, surface),
		Display::Table => {
			measure_table(node, query, content_available, surface)
		}
		// a picture drawn in cells fills its column, as tall as it was drawn
		_ if let Some(drawing) = node.cell_drawing() => {
			UVec2::new(content_available.x, drawing.rows)
		}
		_ if let Some(aspect) = node.intrinsic_aspect() => {
			aspect.size(box_model.width, box_model.height, content_available.x)
		}
		// a raster occupies its box, a terminal's scaled to cells, an explicit
		// `width`/`height` constraining it (a missing axis follows the
		// aspect); the marker alt text presents only when no raster attached.
		// The measure pass is bottom-up, so it cannot know which scroll port the
		// raster will land in and bounds it by the viewport; the layout pass
		// re-sizes it against the real port (see `child_port_rows`).
		_ if let Some(size) = node.raster_size(
			box_model.width,
			box_model.height,
			CellBounds::new(content_available.x, content_available.y),
			surface,
		) =>
		{
			size
		}
		// leaf whose content is generated (the `<hr>` rule, `<img>` alt, a
		// `<select>`'s label). Checked before the value branch: a `<select>`
		// carries its submission state in [`Value`], and its marker — not that
		// raw value — is what renders.
		_ if let Some(marker) =
			node.marker().filter(|_| !node.has_child_nodes(query)) =>
		{
			measure_scaled(
				node.visual_style(),
				marker,
				content_available.x,
				surface,
			)
		}
		// text leaf (eg a paragraph's text node) or a control
		_ if node.has_own_text() => {
			measure_text(node, content_available.x, surface)
		}
		// container of inline content: flow descendants as wrapped text
		_ if establishes_inline_flow(node, query) => {
			measure_inline_flow(node, query, content_available.x, surface)
		}
		// block container: stack children vertically
		_ => measure_block(node, query, content_available, surface, sizes),
	};
	// a horizontal scrollbar takes a row below the content it scrolls
	let content_size = content_size
		+ UVec2::new(
			0,
			horizontal_gutter_rows(node, query, content_available.x, surface),
		);
	// an explicit `width`/`height` overrides the measured content size, so a
	// fixed-size control keeps its footprint instead of hugging its content; a
	// `max-width` caps it and a `min-height` floors it (eg `100vh` to fill the
	// terminal window).
	let content_size = UVec2::new(
		box_model.clamp_width(box_model.width.unwrap_or(content_size.x)),
		box_model.clamp_height(box_model.height.unwrap_or(content_size.y)),
	);
	(content_size + overhead).xok()
}

/// Measure block container: stack children top-to-bottom.
///
/// Height is the sum of child heights (each at least one row, mirroring
/// [`block_layout_rects`]), width the widest child clamped to the content box.
/// In-flow children only: an absolute/fixed child sizes against its containing
/// block, never its parent (eg the sidebar drawer must not inflate the
/// container it overlays).
///
/// Children must already be measured (post-order traversal ensures this).
fn measure_block(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	available: UVec2,
	surface: SurfaceContext,
	sizes: &HashMap<Entity, UVec2>,
) -> UVec2 {
	// a list item holding a nested list reserves a left gutter for its marker
	let gutter = marker_gutter(node, query, surface);
	let mut max_w = 0u32;
	let mut total_h = 0u32;
	let children: Vec<_> = node.flow_child_nodes(query).collect();
	let last = children.len().saturating_sub(1);
	for (i, child) in children.iter().enumerate() {
		let size = sizes
			.get(&child.entity)
			.copied()
			.unwrap_or_else(|| child.intrinsic_size());
		max_w = max_w.max(size.x);
		let mut height = size.y.max(surface.metrics.min_block_extent);
		// the last child's trailing margin doesn't reserve a row, so it can't
		// pad the container's bottom edge (see `node_bottom_margin`).
		if i == last {
			height = height.saturating_sub(node_bottom_margin(child, surface));
		}
		total_h += height;
	}
	UVec2::new((gutter + max_w).min(available.x), total_h)
}

/// The narrowest `node`'s box lays out without breaking a word, in units with
/// its own margin, border and padding (the CSS min-content size, outer).
///
/// A text run is its longest word at its glyph scale, or its longest line when
/// preformatted; a control is its caret cell, since its value is what the user
/// types rather than a size it asks for; a nowrap flex row is its items' side
/// by side; any other box is its widest child. The node's own `width` is not
/// consulted (a flex item's automatic minimum weighs it separately), its
/// children's are (see [`min_content_contribution`]).
pub(crate) fn min_content_width(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> u32 {
	let text = node
		.value()
		.map(|value| value.to_string())
		.or_else(|| node.marker().map(str::to_string));
	let style = node.visual_style();
	let layout = node.layout_style();
	let setting = TextSetting::of(style, surface);
	let content = match text {
		_ if node.is_control() && node.marker().is_none() => {
			setting.extent(UVec2::ONE).x
		}
		Some(text) if is_preformatted(node) => {
			let chars = text.chars().map(|ch| (ch, 0)).collect::<Vec<_>>();
			let columns = split_pre_lines(&chars)
				.iter()
				.map(|line| {
					line.iter().map(|(ch, _)| unicode_width(*ch) as u32).sum()
				})
				.max()
				.unwrap_or(0);
			setting.extent(UVec2::new(columns, 0)).x
		}
		Some(text) => text
			.split(collapsible)
			.map(|word| measure_scaled(style, word, u32::MAX, surface).x)
			.max()
			.unwrap_or(0),
		// a nowrap row cannot break between its items, so they sum
		None if layout.display == Display::Flex
			&& layout.flex_box.wrap == FlexWrap::NoWrap
			&& resolve_direction(layout.flex_box.direction, surface)
				== Direction::Horizontal =>
		{
			let items = node
				.flow_child_nodes(query)
				.map(|child| min_content_contribution(&child, query, surface))
				.collect::<Vec<_>>();
			let gaps = surface
				.gap(layout.flex_box.column_gap, LayoutAxis::Horizontal)
				* (items.len() as u32).saturating_sub(1);
			items.iter().sum::<u32>() + gaps
		}
		None => node
			.flow_child_nodes(query)
			.map(|child| min_content_contribution(&child, query, surface))
			.max()
			.unwrap_or(0),
	};
	content + BoxModel::from_node(node, surface).overhead().x
}

/// The width `node` asks of its container at min-content (the CSS min-content
/// contribution): its [`min_content_width`], or its `width` when set, clamped
/// into its `min-width`/`max-width`.
pub(crate) fn min_content_contribution(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> u32 {
	let box_model = BoxModel::from_node(node, surface);
	let overhead = box_model.overhead().x;
	let content = box_model.width.unwrap_or_else(|| {
		min_content_width(node, query, surface).saturating_sub(overhead)
	});
	box_model.clamp_width(content) + overhead
}

/// The narrowest `node`'s box is laid out, outer, before its content spills
/// from it: its `width` when set, a preformatted line, a row of items side by
/// side, else its widest child's.
///
/// Unlike its [`min_content_width`] text is none of it, since a word too long
/// for its line is broken, nor is what the box clips or scrolls itself.
pub(crate) fn unshrinkable_width(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> u32 {
	let layout = node.layout_style();
	// its lines never wrap, so its measure stands however many runs make one
	if is_preformatted(node) && !layout.clips() {
		return node.intrinsic_size().x;
	}
	let is_row = layout.display == Display::Flex
		&& resolve_direction(layout.flex_box.direction, surface)
			== Direction::Horizontal;
	let box_model = BoxModel::from_node(node, surface);
	let overhead = box_model.overhead().x;
	let content = match box_model.width {
		Some(width) => width,
		None if layout.clips() || node.is_scroll_container() => 0,
		None if is_row => {
			min_content_width(node, query, surface).saturating_sub(overhead)
		}
		None => node
			.flow_child_nodes(query)
			.map(|child| unshrinkable_width(&child, query, surface))
			.max()
			.unwrap_or(0),
	};
	box_model.clamp_width(content) + overhead
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	fn render(bundle: impl Bundle) -> String {
		Buffer::render_oneshot_plain_sized(UVec2::new(20, 10), bundle)
			.trim_lines()
			.lines()
			.map(|line| line.trim_end())
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[beet_core::test]
	fn block_stacks_children_vertically() {
		// a heading and a paragraph are both block: each on its own line(s),
		// stacked top-to-bottom and separated by the block gap (the heading's
		// bottom margin), with trailing blank rows trimmed away.
		render(rsx! {
			<div>
				<h1>"Title"</h1>
				<p>"Body"</p>
			</div>
		})
		.xpect_eq("Title\n\nBody");
	}

	#[beet_core::test]
	fn block_child_text_wraps_and_reserves_height() {
		// a paragraph wider than the viewport wraps to two rows; the block
		// container must reserve both (plus the block gap) so the following
		// block is not clipped: two wrapped rows, a blank gap, then the heading.
		render(rsx! {
			<div>
				<p>"one two three four five six"</p>
				<h2>"End"</h2>
			</div>
		})
		.lines()
		.count()
		.xpect_eq(4);
	}
}
