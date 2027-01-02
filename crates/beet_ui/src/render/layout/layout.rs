//! Layout phase: assign [`LayoutRect`] top-down (pre-order).
//!
//! Each node answers: *"Given the rect I've been granted, how do I distribute
//! space to my children?"*
use super::*;
use crate::render::AUTO_GROW_VIEWPORT_HEIGHT;
use crate::style::Display;
use crate::style::Length;
use crate::style::Position;
use crate::style::PositionStyle;
use crate::style::PositionTry;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

use super::query::LayoutNode;
use super::query::LayoutNodeQuery;

/// The definite screen rect a node occupies, including margin, in signed cell
/// space.
///
/// Written by the layout phase, read by the paint phase. This is the single
/// source of truth for where a node lives on screen. Signed so off-screen,
/// negative-margin, and scrolled geometry are representable, exactly as the DOM
/// positions boxes; the paint pass drops cells with negative coordinates.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct LayoutRect(pub IRect);

/// ECS system: assign [`LayoutRect`] to all nodes top-down.
pub(crate) fn layout_nodes(
	mut params: ParamSet<(
		LayoutNodeQuery,
		Query<&mut LayoutRect>,
		Query<&mut InlineRects>,
		Query<&IntrinsicSize>,
	)>,
	tree: LayoutTree,
	surfaces: SurfaceContexts,
) -> Result {
	for (root, surface) in surfaces.iter() {
		let viewport_size = surface.size;
		let ordered = tree.pre_order(root);

		// Root gets the full viewport rect
		let viewport_rect =
			IRect::new(0, 0, viewport_size.x as i32, viewport_size.y as i32);
		let mut layout_rects = HashMap::<Entity, IRect>::new();
		// but is as tall as it measured where the viewport has no end, its last
		// row being no place for a border
		let mut root_rect = viewport_rect;
		if viewport_size.y >= AUTO_GROW_VIEWPORT_HEIGHT
			&& let Ok(size) = params.p3().get(root)
		{
			root_rect.max.y = size.0.y as i32;
		}
		layout_rects.insert(root, root_rect);
		// The scroll port bounding each node's own box, narrowed as the walk
		// descends into clipping containers (see `child_port`). Nothing clips
		// above the root, so its port is the whole screen.
		let mut ports = HashMap::<Entity, IRect>::new();
		ports.insert(root, viewport_rect);
		// The rect each node's children flow in, inside its padding and beside
		// its bars.
		let mut flows = HashMap::<Entity, IRect>::new();
		// each inline formatting context's spans, where they paint
		let mut inline_rects = HashMap::<Entity, Vec<(Entity, IRect)>>::new();

		// Read phase: use LayoutNodeQuery to distribute rects to children.
		// `managed` holds the structural rows/wrappers a table laid out itself, so
		// the loop doesn't re-flow them as plain blocks.
		{
			let nodes = params.p0();
			// child -> parent, for resolving an absolute element's containing block.
			let parents = parent_map(root, &nodes, &tree);
			let mut managed = HashSet::<Entity>::default();
			// `display: none` subtrees, grown top-down (pre-order visits a parent
			// before its children). An in-flow hidden node is already dropped by its
			// parent's child iteration, but an out-of-flow one is placed against its
			// containing block by `position_node`, which never consults display — so
			// without this the hidden node still earns a rect.
			let mut hidden = HashSet::<Entity>::default();
			for &entity in &ordered {
				let Ok(node) = nodes.unresolved_node(entity) else {
					continue;
				};
				// removed from layout, along with everything beneath it: no rect, so
				// nothing paints and nothing is hit-testable. Tested before `managed`
				// so a table nested in a hidden subtree still propagates hidden to its
				// own descendants.
				if parents
					.get(&entity)
					.is_some_and(|parent| hidden.contains(parent))
					|| node.layout_style().display == Display::None
				{
					hidden.insert(entity);
					continue;
				}
				if managed.contains(&entity) {
					continue;
				}

				// position the node before laying out its children: a relative box
				// shifts (carrying its content), an absolute/fixed box is placed
				// against its containing block (its in-flow parent skipped it), so its
				// subtree then lays out within the positioned rect.
				let port = ports.get(&entity).copied().unwrap_or(viewport_rect);
				position_node(
					entity,
					&node,
					&nodes,
					&parents,
					surface,
					port,
					&flows,
					&mut layout_rects,
				);

				let Some(&node_rect) = layout_rects.get(&entity) else {
					continue;
				};

				// an `auto` container's bars are needed by what overflows it, which
				// only laying its children out says: where they do they are laid
				// out again beside the bar, one once needed being kept
				let content_rect =
					BoxModel::from_node(&node, surface).content_rect(node_rect);
				let mut gutters = ScrollGutters::always(&node);
				loop {
					let flow = inset_rect(
						content_rect,
						gutters.inset(surface.metrics.scrollbar),
					);
					flows.insert(entity, flow);
					// this node's children are bounded by its own scrollport when
					// it clips, else by whatever port bounds the node itself.
					let child_port = child_port(&node, flow, port);
					for child in tree.children_of(entity) {
						ports.insert(child, child_port);
					}
					let child_port_rows = child_port.height().max(0) as u32;

					match node.layout_style().display {
						Display::Flex => flex_layout_rects(
							&node,
							&nodes,
							flow,
							surface,
							&mut layout_rects,
							child_port_rows,
						)?,
						Display::Grid => grid_layout_rects(
							&node,
							&nodes,
							flow,
							surface,
							&mut layout_rects,
						)?,
						Display::Table => table_layout_rects(
							&node,
							&nodes,
							flow,
							surface,
							&mut layout_rects,
							&mut managed,
							child_port_rows,
						)?,
						// a list item lays out as a block; its marker is drawn by the
						// decorator, so charcell treats `list-item` identically to
						// `block`. A table cell flows its own content as a block
						// within its grid rect.
						Display::Block
						| Display::ListItem
						| Display::TableCell => block_layout_rects(
							&node,
							&nodes,
							flow,
							surface,
							&mut layout_rects,
							child_port_rows,
						)?,
						Display::Inline => inline_layout_rects(
							&node,
							&nodes,
							flow,
							surface,
							&mut layout_rects,
						)?,
						// removed from layout, already skipped with its subtree above
						Display::None => {}
					}
					let needed = gutters.union(node_gutters(
						&node,
						&nodes,
						content_rect,
						surface,
						Some(&layout_rects),
					));
					if needed == gutters {
						break;
					}
					gutters = needed;
				}
				if establishes_inline_flow(&node, &nodes) {
					// the content scrolls with its owner's own offset, as paint
					// shifts it
					let content = translate_rect(
						BoxModel::from_node(&node, surface)
							.content_rect(node_rect),
						-node.scroll_offset(),
					);
					let (_, spans) =
						place_inline_spans(&node, &nodes, content, surface);
					inline_rects.insert(
						entity,
						spans
							.into_iter()
							.map(|placed| (placed.span.entity, placed.rect))
							.collect(),
					);
				}
			}
		}

		// Write phase: flush computed rects to ECS components. A node that earned
		// no rect this pass is zeroed rather than left holding its last one: a
		// stale rect never paints (paint skips `display: none`) but still hits, an
		// invisible click shield over whatever is beneath it.
		for &entity in &ordered {
			let rect = layout_rects.get(&entity).copied().unwrap_or_default();
			if let Ok(mut layout_rect) = params.p1().get_mut(entity) {
				layout_rect.set_if_neq(LayoutRect(rect));
			}
			let spans = inline_rects.remove(&entity).unwrap_or_default();
			if let Ok(mut inline) = params.p2().get_mut(entity) {
				inline.set_if_neq(InlineRects(spans));
			}
		}
	}
	Ok(())
}

/// The scroll port bounding a node's children, in their layout space: the
/// window its own scrollport currently shows inside its padding when it clips
/// its overflow (nothing inside a scroll port can ever be shown outside the
/// port), else the port it `inherited`. `flow` is the rect its children flow in.
///
/// Layout is unscrolled and paint translates a scroll container's descendants
/// by `-offset`, so the window is that rect shifted by the offset. Its
/// rows bound the sizing of any raster laid out below, so a picture is
/// contained by the port it scrolls in — a nested pane or sidebar just as much
/// as the window — and its rect is what a flipping box ([`PositionTry`]) must
/// fit in.
fn child_port(node: &LayoutNode, flow: IRect, inherited: IRect) -> IRect {
	match node.is_scroll_container() || node.layout_style().clips() {
		true => translate_rect(flow, node.scroll_offset()),
		false => inherited,
	}
}

/// Block flow: stack children top-to-bottom in `content_rect`, each taking its
/// full width.
///
/// `port_rows` is the scroll port height bounding the children laid out here
/// (see [`resolve_height`]).
pub(crate) fn block_layout_rects(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	content_rect: IRect,
	surface: SurfaceContext,
	layout_rects: &mut HashMap<Entity, IRect>,
	port_rows: u32,
) -> Result {
	let containing = UVec2::new(
		content_rect.width().max(0) as u32,
		content_rect.height().max(0) as u32,
	);
	// a list item's marker occupies a left gutter; its children are inset past
	// it (the marker itself paints into the gutter in the paint phase).
	let gutter = marker_gutter(node, query, surface) as i32;
	let child_min_x = (content_rect.min.x + gutter).min(content_rect.max.x);
	let full_width = (content_rect.max.x - child_min_x).max(0) as u32;
	let mut child_y = content_rect.min.y;
	// a scroll container lays out its full content past the scrollport (the
	// scrollable overflow region), so children are not clipped to it.
	let scrolls = node.is_scroll_container();
	// out-of-flow (absolute/fixed) children are skipped here and placed in the
	// positioning pass, so in-flow siblings lay out as if they are absent.
	let children: Vec<_> = node.flow_child_nodes(query).collect();
	let last = children.len().saturating_sub(1);
	for (i, child) in children.iter().enumerate() {
		// stop once past the content box, unless this is a scroll container whose
		// overflow is meant to extend below the scrollport.
		if !scrolls && child_y >= content_rect.max.y {
			break;
		}
		// an explicit (percent/absolute) width takes the child off full-bleed block
		// flow, clamped to the available width; otherwise it fills the content box.
		// A raster is a replaced element: like CSS `width: auto` on an
		// `<img>`, its box hugs the raster's cell width (aspect-derived from an
		// explicit height when one is given), narrowed to hold the aspect when its
		// rows would outgrow the scroll port.
		let (explicit_w, explicit_h) =
			explicit_box_size(child, surface, containing);
		let raster_w = child
			.raster_size(
				explicit_w,
				explicit_h,
				CellBounds::new(full_width, port_rows),
				surface,
			)
			.map(|size| size.x);
		let child_width = explicit_w
			.or(raster_w)
			.unwrap_or(full_width)
			.min(full_width);
		// height resolved at the assigned width, not the wider measured width, so
		// a narrowed column reserves every wrapped row instead of clipping the tail.
		let child_height = explicit_h.unwrap_or_else(|| {
			resolve_height(child, query, child_width, surface, port_rows)
		});
		// the last child keeps its full box so its own bottom-margin inset never
		// clips content; the container was already measured one margin shorter
		// (see `node_bottom_margin`), so that empty trailing-margin row simply
		// spills into the container's bottom padding rather than reserving a gap.
		// a scroll container never clamps a child to the scrollport.
		let bottom = if scrolls || i == last {
			child_y + child_height as i32
		} else {
			(child_y + child_height as i32).min(content_rect.max.y)
		};
		let child_rect = IRect::new(
			child_min_x,
			child_y,
			(child_min_x + child_width as i32).min(content_rect.max.x),
			bottom,
		);
		layout_rects.insert(child.entity, child_rect);
		child_y += child_height.max(surface.metrics.min_block_extent) as i32;
	}
	Ok(())
}

/// Inline flow: place children left-to-right, wrapping rows when width is exceeded.
///
/// Each row's height equals the tallest child in that row.
pub(crate) fn inline_layout_rects(
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	content_rect: IRect,
	surface: SurfaceContext,
	layout_rects: &mut HashMap<Entity, IRect>,
) -> Result {
	let max_width = content_rect.width().max(0) as u32;

	// Form rows: greedily pack children left-to-right, wrapping as needed
	let mut rows: Vec<Vec<(Entity, UVec2)>> = Vec::new();
	let mut current_row: Vec<(Entity, UVec2)> = Vec::new();
	let mut current_row_width = 0u32;

	for child in node.flow_child_nodes(query) {
		let size = child.intrinsic_size();
		if !current_row.is_empty() && current_row_width + size.x > max_width {
			rows.push(core::mem::take(&mut current_row));
			current_row_width = 0;
		}
		current_row_width += size.x;
		current_row.push((child.entity, size));
	}
	if !current_row.is_empty() {
		rows.push(current_row);
	}

	// Assign rects: rows stack vertically, children in each row sit side-by-side
	let mut row_y = content_rect.min.y;
	for row in &rows {
		let row_height = row.iter().map(|(_, s)| s.y).max().unwrap_or(1);
		if row_y >= content_rect.max.y {
			break;
		}
		let mut child_x = content_rect.min.x;
		for &(entity, size) in row {
			let child_rect = IRect::new(
				child_x,
				row_y,
				(child_x + size.x as i32).min(content_rect.max.x),
				(row_y + size.y as i32).min(content_rect.max.y),
			);
			layout_rects.insert(entity, child_rect);
			child_x += size.x as i32;
		}
		row_y += row_height.max(surface.metrics.min_block_extent) as i32;
	}
	Ok(())
}

// ── Positioning ───────────────────────────────────────────────────────────────

/// Build a child -> parent map over the buffer tree, for resolving an absolute
/// element's containing block by walking ancestors.
fn parent_map(
	root: Entity,
	query: &LayoutNodeQuery,
	tree: &LayoutTree,
) -> HashMap<Entity, Entity> {
	let mut parents = HashMap::<Entity, Entity>::default();
	for entity in tree.pre_order(root) {
		if query.unresolved_node(entity).is_err() {
			continue;
		}
		for child in tree.children_of(entity) {
			parents.insert(child, entity);
		}
	}
	parents
}

/// Place a positioned node, mutating its rect in `layout_rects`. A static node is
/// left in its flow rect. Called in pre-order before the node's children lay out,
/// so an absolute box (skipped by its in-flow parent) is positioned first and its
/// subtree then flows within the new rect. `port` is the scroll port the node is
/// shown in (see [`child_port`]), what a `position-try-fallbacks` box must fit,
/// and `flows` the rects its ancestors' children flow in.
fn position_node(
	entity: Entity,
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	parents: &HashMap<Entity, Entity>,
	surface: SurfaceContext,
	port: IRect,
	flows: &HashMap<Entity, IRect>,
	layout_rects: &mut HashMap<Entity, IRect>,
) {
	let style = node.position_style();
	match style.position {
		Position::Static => {}
		Position::Relative => {
			// translate the flow rect by (left - right, top - bottom); the flow slot
			// is preserved (siblings already laid out around the static position).
			let Some(&rect) = layout_rects.get(&entity) else {
				return;
			};
			let containing = containing_size(rect);
			let dx = inset_axis(
				style.left(),
				style.right(),
				surface,
				containing.x,
				true,
			);
			let dy = inset_axis(
				style.top(),
				style.bottom(),
				surface,
				containing.y,
				false,
			);
			layout_rects
				.insert(entity, translate_rect(rect, IVec2::new(dx, dy)));
		}
		Position::Absolute | Position::Fixed => {
			let block = match style.position {
				Position::Fixed => IRect::new(
					0,
					0,
					surface.size.x as i32,
					surface.size.y as i32,
				),
				// absolute: nearest positioned ancestor's padding box, else viewport
				_ => containing_block(
					entity,
					query,
					parents,
					layout_rects,
					surface,
				),
			};
			let rect = absolute_rect(node, &style, block, surface);
			let rect = match style.try_fallbacks {
				PositionTry::None => rect,
				PositionTry::FlipBlock => {
					flip_block_to_fit(node, &style, block, surface, port, rect)
				}
			};
			layout_rects.insert(entity, rect);
		}
		Position::Sticky => {
			sticky_clamp(
				entity,
				node,
				query,
				parents,
				surface,
				flows,
				layout_rects,
			);
		}
	}
}

/// The containing block (padding box) for an absolute node: the nearest ancestor
/// with `position != static`, else the viewport. Reads the ancestor's
/// already-positioned rect from `layout_rects` via its box model padding box.
fn containing_block(
	entity: Entity,
	query: &LayoutNodeQuery,
	parents: &HashMap<Entity, Entity>,
	layout_rects: &HashMap<Entity, IRect>,
	surface: SurfaceContext,
) -> IRect {
	let mut current = entity;
	while let Some(&parent) = parents.get(&current) {
		if let Ok(parent_node) = query.unresolved_node(parent) {
			if parent_node.position_style().is_positioned() {
				// read the parent's current (possibly just-positioned) rect from the
				// map, not its stale ECS component which is flushed only after layout.
				let rect = layout_rects
					.get(&parent)
					.copied()
					.unwrap_or_else(|| parent_node.layout_rect());
				return BoxModel::from_node(&parent_node, surface)
					.inner_rect(rect);
			}
		}
		current = parent;
	}
	IRect::new(0, 0, surface.size.x as i32, surface.size.y as i32)
}

/// The rect of an absolute/fixed box within its containing `block`.
///
/// Each axis: with both insets set (and no explicit size) the box stretches
/// between them; with one inset it anchors to that edge at its content/explicit
/// size; with neither it stays at the block's start edge (static-ish fallback).
/// Sizes resolve against the block (so a percent width/max-width means "of the
/// containing block", as in flow layout) and route through the
/// `min-width`/`max-width` bounds like every other sized box (eg the narrow
/// sidebar drawer's `max-width: 100%` capping its rail width to the surface).
fn absolute_rect(
	node: &LayoutNode,
	style: &PositionStyle,
	block: IRect,
	surface: SurfaceContext,
) -> IRect {
	let block_w = (block.width().max(0)) as u32;
	let block_h = (block.height().max(0)) as u32;
	let box_model =
		BoxModel::from_node_in(node, surface, UVec2::new(block_w, block_h));
	let intrinsic = node.intrinsic_size();

	let (left, right) = (
		style.left().map(|l| inset_units(l, surface, block_w, true)),
		style
			.right()
			.map(|l| inset_units(l, surface, block_w, true)),
	);
	let (top, bottom) = (
		style.top().map(|l| inset_units(l, surface, block_h, false)),
		style
			.bottom()
			.map(|l| inset_units(l, surface, block_h, false)),
	);
	let overhead = box_model.overhead();
	let explicit_w = box_model.width.map(|w| w + overhead.x);
	let explicit_h = box_model.height.map(|h| h + overhead.y);

	let (x0, x1) = axis_extent(
		block.min.x,
		block.max.x,
		left,
		right,
		explicit_w,
		intrinsic.x,
		|len| {
			clamp_outer(
				len,
				box_model.min_width,
				box_model.max_width,
				overhead.x,
			)
		},
	);
	let (y0, y1) = axis_extent(
		block.min.y,
		block.max.y,
		top,
		bottom,
		explicit_h,
		intrinsic.y,
		|len| {
			clamp_outer(
				len,
				box_model.min_height,
				box_model.max_height,
				overhead.y,
			)
		},
	);
	IRect::new(x0, y0, x1, y1)
}

/// `position-try-fallbacks: flip-block`: keep the box's `natural` rect when its
/// rows fit the `port`, else the rect its insets mirrored across the block axis
/// give (a `top: 100%` dropdown reopening above its control as `bottom: 100%`)
/// when that fits, else whichever of the two has more room, capped to that
/// room. The cap trims the edge away from the anchor, so the box stays attached
/// to it and a scroll container scrolls what was trimmed.
///
/// The flip-and-size rule every native select and completion popup follows,
/// decided here because only the layout pass knows both the anchor's rect and
/// the port's, the same resolution a raster's sizing makes against its port.
fn flip_block_to_fit(
	node: &LayoutNode,
	style: &PositionStyle,
	block: IRect,
	surface: SurfaceContext,
	port: IRect,
	natural: IRect,
) -> IRect {
	let fits =
		|rect: IRect| rect.min.y >= port.min.y && rect.max.y <= port.max.y;
	if fits(natural) {
		return natural;
	}
	let flipped_style = style.flipped_block();
	let flipped = absolute_rect(node, &flipped_style, block, surface);
	if fits(flipped) {
		return flipped;
	}
	// neither fits: the side with more room between the anchor and the port edge
	let room = |rect: IRect, from_bottom: bool| {
		if from_bottom {
			rect.max.y - port.min.y
		} else {
			port.max.y - rect.min.y
		}
	};
	let (natural_room, flipped_room) = (
		room(natural, style.hangs_from_bottom()),
		room(flipped, flipped_style.hangs_from_bottom()),
	);
	if flipped_room > natural_room {
		cap_to_port(flipped, port, flipped_style.hangs_from_bottom())
	} else {
		cap_to_port(natural, port, style.hangs_from_bottom())
	}
}

/// Trim `rect`'s rows to `port` on the edge away from its anchor: a box hanging
/// from its `bottom` loses rows at the top, any other loses them at the bottom.
/// Never inverts, so an anchor already past the port leaves an empty box.
fn cap_to_port(mut rect: IRect, port: IRect, hangs_from_bottom: bool) -> IRect {
	if hangs_from_bottom {
		rect.min.y = rect.min.y.max(port.min.y).min(rect.max.y);
	} else {
		rect.max.y = rect.max.y.min(port.max.y).max(rect.min.y);
	}
	rect
}

/// Clamp an outer (border-box) `len` into content-box `min`/`max` bounds
/// widened by the box's `overhead`, cap first then floor like
/// [`BoxModel::clamp_width`].
fn clamp_outer(
	len: i32,
	min: Option<u32>,
	max: Option<u32>,
	overhead: u32,
) -> i32 {
	let capped = max.map_or(len, |max| len.min((max + overhead) as i32));
	min.map_or(capped, |min| capped.max((min + overhead) as i32))
}

/// Resolve one axis of an absolute box to `(start, end)` within `[block_min,
/// block_max]`, given the leading/trailing insets, an explicit size, the
/// content size fallback, and the box's min/max `clamp` (applied to every
/// resolved length, the stretch included; an over-constrained stretch keeps its
/// leading anchor, like CSS resolving the conflict against the trailing inset).
fn axis_extent(
	block_min: i32,
	block_max: i32,
	lead: Option<i32>,
	trail: Option<i32>,
	explicit: Option<u32>,
	content: u32,
	clamp: impl Fn(i32) -> i32,
) -> (i32, i32) {
	match (lead, trail, explicit) {
		// both insets, no explicit size: stretch between them
		(Some(a), Some(b), None) => {
			let start = block_min + a;
			(start, start + clamp(block_max - b - start))
		}
		// trailing inset wins the anchor when there's a size
		(_, Some(b), size) => {
			let len = clamp(size.unwrap_or(content) as i32);
			let end = block_max - b;
			(end - len, end)
		}
		// leading inset (or neither): anchor to the start edge
		(lead, None, size) => {
			let start = block_min + lead.unwrap_or(0);
			(start, start + clamp(size.unwrap_or(content) as i32))
		}
	}
}

/// Clamp a sticky node within its nearest scroll container's padding using
/// its insets and the container's scroll offset.
///
/// Sticky lays out in flow, then once the container scrolls past the node's flow
/// position the node pins to the padding's edge (per the active inset), and
/// un-pins again at the container's far edge.
fn sticky_clamp(
	entity: Entity,
	node: &LayoutNode,
	query: &LayoutNodeQuery,
	parents: &HashMap<Entity, Entity>,
	surface: SurfaceContext,
	flows: &HashMap<Entity, IRect>,
	layout_rects: &mut HashMap<Entity, IRect>,
) {
	let Some(&rect) = layout_rects.get(&entity) else {
		return;
	};
	// find the nearest scroll-container ancestor and its scroll offset.
	let mut current = entity;
	let scroller = loop {
		let Some(&parent) = parents.get(&current) else {
			return; // no scroll container: sticky behaves as relative-at-zero
		};
		if let Ok(parent_node) = query.unresolved_node(parent) {
			if parent_node.is_scroll_container() {
				break parent_node;
			}
		}
		current = parent;
	};
	let style = node.position_style();
	// as a browser's, a sticky node pins inside its scroller's padding
	let Some(&port) = flows.get(&scroller.entity) else {
		return;
	};
	let offset = scroller.scroll_offset();
	// the node's flow position is fixed in content space; as the container
	// scrolls (offset), the painted position shifts by -offset. Sticky pins the
	// painted top to `port.min.y + top` once it would scroll above that.
	let mut sticky = rect;
	if let Some(top) = style.top() {
		let pin = port.min.y + inset_units(top, surface, 0, false);
		// painted top after scroll = rect.min.y - offset.y; pin to `pin` if higher
		let painted_top = rect.min.y - offset.y;
		if painted_top < pin {
			// shift down so the painted top sits at the pin (add offset back + delta)
			let delta = pin - painted_top;
			sticky = translate_rect(sticky, IVec2::new(0, delta));
		}
	}
	if let Some(left) = style.left() {
		let pin = port.min.x + inset_units(left, surface, 0, true);
		let painted_left = rect.min.x - offset.x;
		if painted_left < pin {
			let delta = pin - painted_left;
			sticky = translate_rect(sticky, IVec2::new(delta, 0));
		}
	}
	layout_rects.insert(entity, sticky);
}

/// One axis of a relative offset: `lead - trail` in cells, each `auto` (`None`)
/// resolving to 0, against the `containing` extent.
fn inset_axis(
	lead: Option<Length>,
	trail: Option<Length>,
	surface: SurfaceContext,
	containing: u32,
	x_axis: bool,
) -> i32 {
	let lead = lead
		.map(|l| inset_units(l, surface, containing, x_axis))
		.unwrap_or(0);
	let trail = trail
		.map(|l| inset_units(l, surface, containing, x_axis))
		.unwrap_or(0);
	lead - trail
}

/// The size of a rect as a `UVec2` (for resolving percentage insets).
fn containing_size(rect: IRect) -> UVec2 {
	UVec2::new(rect.width().max(0) as u32, rect.height().max(0) as u32)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::input::ScrollPosition;
	use crate::style::*;
	use bevy::math::IRect;
	use bevy::math::IVec2;

	fn render(bundle: impl Bundle) -> String {
		Buffer::render_oneshot_plain_sized(UVec2::new(20, 10), bundle)
			.trim_lines()
	}

	/// A [`LayoutRect`] holds a signed rect with a negative origin (off the
	/// top-left of the viewport), and the paint boundary drops the cells that fall
	/// outside the buffer while keeping the in-bounds remainder.
	#[beet_core::test]
	fn negative_origin_rect_clips_at_paint_boundary() {
		// round-trips a negative-origin rect unchanged
		let rect = IRect::new(-2, -1, 3, 2);
		LayoutRect(rect).0.xpect_eq(rect);

		// the paint boundary drops any cell with a negative component
		Clip::NONE.cell(IVec2::new(-1, 0)).xpect_eq(None);
		Clip::NONE.cell(IVec2::new(0, -1)).xpect_eq(None);
		Clip::NONE
			.cell(IVec2::new(1, 2))
			.xpect_eq(Some(UVec2::new(1, 2)));

		// filling that rect into a small buffer paints only the on-screen
		// quadrant (x in 0..3, y in 0..2), leaving the off-screen rows/cols blank
		let mut buffer = Buffer::new(UVec2::new(5, 5));
		buffer.fill_rect(
			rect,
			Cell::new("x", VisualStyle::default(), Entity::PLACEHOLDER),
			Clip::NONE,
		);
		let painted: Vec<UVec2> =
			buffer.iter_cells().map(|(pos, _)| pos).collect();
		painted
			.iter()
			.all(|pos| pos.x < 3 && pos.y < 2)
			.xpect_true();
		painted.contains(&UVec2::new(0, 0)).xpect_true();
		painted.contains(&UVec2::new(2, 1)).xpect_true();
	}

	/// The page chrome fills the fixed terminal viewport like the web: the body's
	/// flex column stretches the header/footer to full width (`align-items:
	/// stretch` filling the container, not just the content), `min-height: 100vh`
	/// plus the container's `flex-grow` pins the footer to the bottom row, and the
	/// container's row stretches the sidebar to full height so its right divider
	/// runs the whole rail. Regression for the terminal surface rendering
	/// content-sized: a short header, a content-height sidebar border.
	#[beet_core::test]
	fn page_chrome_fills_viewport() {
		use crate::prelude::*;
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		)
			.into_world();
		let root = world
			.spawn_template(rsx! {
				<html lang="en">
					<body {Classes::new([classes::PAGE])}>
						<header {Classes::new([classes::APP_BAR])}>"Header"</header>
						<div {Classes::new([classes::CONTAINER])}>
							<nav {Classes::new([classes::SIDEBAR])}>"Nav"</nav>
							<main>"Content"</main>
						</div>
						<footer>"Footer"</footer>
					</body>
				</html>
			})
			.unwrap()
			.id();
		// 100 cells: wide enough that the rail stays above the responsive
		// collapse breakpoint (90 columns, see `sidebar_collapses_below_breakpoint`)
		let size = UVec2::new(100, 24);
		world
			.entity_mut(root)
			.insert(Buffer::new(size).into_double_buffer());
		world.run_schedule(beet_core::prelude::PostParseTree);
		let rects = world
			.run_system_once(|q: Query<(&Element, &LayoutRect)>| {
				q.iter()
					.map(|(el, r)| (el.tag().to_string(), r.0))
					.collect::<HashMap<_, _>>()
			})
			.unwrap();
		let rect = |tag: &str| rects[tag];
		// header and footer span the full viewport width
		rect("header").width().xpect_eq(100);
		rect("footer").width().xpect_eq(100);
		// the footer pins to the bottom row of the 24-row viewport
		rect("footer").max.y.xpect_eq(24);
		// the sidebar rail runs the full height of the content row (its divider too)
		let container = rect("div");
		rect("nav").height().xpect_eq(container.height());
		(container.height() > 10).xpect_true();
	}

	/// The content measure applies in the terminal too: on a wide viewport a
	/// `main > *` child stops at the 70-cell measure and `align-items: center`
	/// insets it equally. End-to-end regression for the charcell cascade honoring
	/// the child combinator (previously web-only, so the terminal ignored it), and
	/// for a markdown table's wrapper outranking the measure with a width of its
	/// own, stretching the table past the prose column.
	#[beet_core::test]
	fn main_content_measure_caps_in_terminal() {
		use crate::prelude::*;
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		)
			.into_world();
		let root = world
			.spawn_template(rsx! {
				<html lang="en">
					<body {Classes::new([classes::PAGE])}>
						<div {Classes::new([classes::CONTAINER])}>
							<main>
								<section>"content"</section>
								<Table><tr><td>"cell"</td></tr></Table>
							</main>
						</div>
					</body>
				</html>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Buffer::new(UVec2::new(100, 24)).into_double_buffer());
		world.run_schedule(beet_core::prelude::PostParseTree);
		// keyed by tag, the table wrapper by its class to tell it from the
		// container `div`
		let rects = world
			.run_system_once(
				|q: Query<(&Element, &LayoutRect, Option<&Classes>)>| {
					q.iter()
						.map(|(el, rect, class_set)| {
							let key = match class_set.is_some_and(|class_set| {
								class_set.contains_name(&classes::TABLE_SCROLL)
							}) {
								true => classes::TABLE_SCROLL.to_string(),
								false => el.tag().to_string(),
							};
							(key, rect.0)
						})
						.collect::<HashMap<_, _>>()
				},
			)
			.unwrap();
		let (main, section) = (rects["main"], rects["section"]);
		// capped at the 70-cell measure, not main's ~100-cell width
		section.width().xpect_eq(70);
		// centered: inset from the left, with equal gaps either side (±1 for an
		// odd remainder).
		let (left, right) =
			(section.min.x - main.min.x, main.max.x - section.max.x);
		(left > 1).xpect_true();
		((left - right).abs() <= 1).xpect_true();
		// the table wrapper, a direct child too, keeps to the same column
		let table_scroll = rects[classes::TABLE_SCROLL.to_string().as_str()];
		(table_scroll.min.x, table_scroll.max.x)
			.xpect_eq((section.min.x, section.max.x));
	}

	/// The web's narrow-screen sidebar collapse applies in the terminal too:
	/// the same `MaxWidth`-gated rules hide the rail and reveal the menu button
	/// at or below the breakpoint (`SIDEBAR_BREAKPOINT_PX` = 90 columns via
	/// `SurfaceMetrics::CHARCELL`'s media px, boundary inclusive like CSS `max-width`), and a
	/// live resize across it re-resolves the cascade both ways. End-to-end
	/// regression for width-gated media in the charcell cascade (previously
	/// web-only, so the terminal always kept the rail).
	#[beet_core::test]
	fn sidebar_collapses_below_breakpoint() {
		use crate::prelude::*;
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		)
			.into_world();
		let root = world
			.spawn_template(rsx! {
				<html lang="en">
					<body {Classes::new([classes::PAGE])}>
						<header {Classes::new([classes::APP_BAR])}>
							<button {Classes::new([classes::MENU_BUTTON])}>"☰"</button>
						</header>
						<div {Classes::new([classes::CONTAINER])}>
							<nav {Classes::new([classes::SIDEBAR])}>"Nav"</nav>
							<main>"Content"</main>
						</div>
					</body>
				</html>
			})
			.unwrap()
			.id();
		let display = |world: &mut World, tag: &'static str| {
			world
				.run_system_once(
					move |query: Query<(&Element, &LayoutStyle)>| {
						query
							.iter()
							.find(|(el, _)| el.tag() == tag)
							.map(|(_, layout)| layout.display)
							.unwrap()
					},
				)
				.unwrap()
		};
		// wide: the rail shows, the toggle stays hidden
		world
			.entity_mut(root)
			.insert(Buffer::new(UVec2::new(100, 24)).into_double_buffer());
		world.run_schedule(beet_core::prelude::PostParseTree);
		display(&mut world, "nav").xpect_not_eq(Display::None);
		display(&mut world, "button").xpect_eq(Display::None);
		// one column above the breakpoint: still wide
		world
			.entity_mut(root)
			.get_mut::<DoubleBuffer>()
			.unwrap()
			.resize(UVec2::new(91, 24));
		world.run_schedule(beet_core::prelude::PostParseTree);
		display(&mut world, "nav").xpect_not_eq(Display::None);
		display(&mut world, "button").xpect_eq(Display::None);
		// exactly the breakpoint: collapsed (inclusive, like CSS `max-width`)
		world
			.entity_mut(root)
			.get_mut::<DoubleBuffer>()
			.unwrap()
			.resize(UVec2::new(90, 24));
		world.run_schedule(beet_core::prelude::PostParseTree);
		display(&mut world, "nav").xpect_eq(Display::None);
		display(&mut world, "button").xpect_eq(Display::Flex);
		// and the collapsed rail holds NO rect. Below the breakpoint the drawer is
		// `position: absolute`, and the positioning pass placed out-of-flow nodes
		// without consulting display, so the hidden rail kept its full-height rect
		// from the wide pass: invisible (paint skips it) yet winning every
		// hit-test in its column, an unclickable stripe down the left of the page.
		world
			.run_system_once(|query: Query<(&Element, &LayoutRect)>| {
				query
					.iter()
					.find(|(el, _)| el.tag() == "nav")
					.map(|(_, rect)| rect.0)
					.unwrap()
			})
			.unwrap()
			.is_empty()
			.xpect_true();
		// well below: the rail stays collapsed behind the toggle
		world
			.entity_mut(root)
			.get_mut::<DoubleBuffer>()
			.unwrap()
			.resize(UVec2::new(40, 24));
		world.run_schedule(beet_core::prelude::PostParseTree);
		display(&mut world, "nav").xpect_eq(Display::None);
		display(&mut world, "button").xpect_eq(Display::Flex);
		// and back up: the rail returns, the toggle hides again
		world
			.entity_mut(root)
			.get_mut::<DoubleBuffer>()
			.unwrap()
			.resize(UVec2::new(100, 24));
		world.run_schedule(beet_core::prelude::PostParseTree);
		display(&mut world, "nav").xpect_not_eq(Display::None);
		display(&mut world, "button").xpect_eq(Display::None);
	}

	#[beet_core::test]
	fn inline_places_children_side_by_side() {
		let out = render((
			LayoutStyle {
				display: Display::Inline,
				..default()
			},
			children![rsx! {"A"}, rsx! {"B"}, rsx! {"C"}],
		));
		// All three children should appear on the same line
		let first_line = out.lines().next().unwrap_or("");
		first_line.xpect_contains("A");
		first_line.xpect_contains("B");
		first_line.xpect_contains("C");
	}

	#[beet_core::test]
	fn inline_wraps_when_overflowing() {
		let out = Buffer::render_oneshot_plain_sized(
			UVec2::new(10, 10),
			(
				LayoutStyle {
					display: Display::Inline,
					..default()
				},
				children![rsx! {"Hello"}, rsx! {"World"}, rsx! {"Foo"},],
			),
		)
		.trim_lines();
		// Should wrap — not all on one line since 5+5+3 = 13 > 10
		let lines: Vec<&str> = out.lines().collect();
		(lines.len() >= 2).xpect_true();
	}

	/// The width in cells of the background fill on row `y` of `buffer`.
	fn fill_width(buffer: &Buffer, bg: Color, y: u32) -> usize {
		buffer
			.iter_cells()
			.filter(|(pos, cell)| {
				pos.y == y && cell.style.background == Some(bg)
			})
			.count()
	}

	/// A block child carrying `box_style`, filled with `bg`. Wrapped in an explicit
	/// block container so the child is block-level (an inline-level node would not
	/// get a box fill, matching CSS).
	fn bg_block(box_style: BoxStyle, bg: Color) -> impl Bundle {
		(LayoutStyle::default(), children![(
			LayoutStyle::default(),
			box_style,
			VisualStyle {
				background: Some(bg),
				..default()
			},
			children![rsx! {"x"}],
		)])
	}

	/// A block child whose `width` is the given [`Length`], filled with `bg`.
	fn sized_block(width: Length, bg: Color) -> impl Bundle {
		bg_block(
			BoxStyle {
				width: Some(width),
				..default()
			},
			bg,
		)
	}

	/// A percentage `width` resolves against the containing block in the layout
	/// pass (the measure pass leaves it content-sized), so a `width: 50%` block in
	/// block flow occupies half its container's content width on the terminal.
	#[beet_core::test]
	fn percent_width_resolves_against_container() {
		let bg = Color::srgb(0.2, 0.4, 0.8);
		let buffer = Buffer::new(UVec2::new(20, 4))
			.populate(sized_block(Length::Percent(50.), bg));
		// the half-width fill covers 10 of the 20 columns on the first row
		fill_width(&buffer, bg, 0).xpect_eq(10);
	}

	/// A viewport-relative `width` resolves against the real viewport in both
	/// passes (the viewport is always known), so a `width: 50vw` block on a
	/// 20-column buffer is 10 columns wide.
	#[beet_core::test]
	fn viewport_width_resolves_against_viewport() {
		let bg = Color::srgb(0.8, 0.3, 0.2);
		let buffer = Buffer::new(UVec2::new(20, 4))
			.populate(sized_block(Length::ViewportWidth(50.), bg));
		fill_width(&buffer, bg, 0).xpect_eq(10);
	}

	/// `min-width` floors a box narrower than it, growing a two-cell width up to it.
	#[beet_core::test]
	fn min_width_floors_narrow_box() {
		let bg = Color::srgb(0.2, 0.4, 0.8);
		let buffer = Buffer::new(UVec2::new(20, 4)).populate(bg_block(
			BoxStyle {
				width: Some(Length::Rem(2.)),
				min_width: Some(Length::Rem(8.)),
				..default()
			},
			bg,
		));
		fill_width(&buffer, bg, 0).xpect_eq(8);
	}

	/// `max-height` caps a box, clamping an explicit six-row height to two rows.
	#[beet_core::test]
	fn max_height_caps_box() {
		let bg = Color::srgb(0.2, 0.4, 0.8);
		let buffer = Buffer::new(UVec2::new(20, 8)).populate(bg_block(
			BoxStyle {
				height: Some(Length::Rem(6.)),
				max_height: Some(Length::Rem(2.)),
				..default()
			},
			bg,
		));
		// rows 0-1 are painted; row 2 is past the two-row cap
		(fill_width(&buffer, bg, 1) > 0).xpect_true();
		fill_width(&buffer, bg, 2).xpect_eq(0);
	}

	/// No rendered line may exceed the buffer width, otherwise the terminal
	/// soft-wraps and content appears a column too wide (see the `layout` example).
	#[beet_core::test]
	fn never_renders_wider_than_buffer() {
		let bordered =
			BoxStyle::default().with_border(Spacing::all(Length::Rem(1.)));
		let width = 12;
		// a grow box filling the line, an unbreakable run, and wide chars that
		// would straddle the right edge all stay within the buffer width.
		let bundle = (
			LayoutStyle::flex_row().column_gap(Length::Rem(1.)),
			children![
				(rsx! { "中文日本語ＡＢＣ" }, bordered.clone()),
				(
					rsx! { "Supercalifragilistic" },
					bordered.clone(),
					LayoutStyle::default().with_flex_grow(1.)
				),
			],
		);
		Buffer::render_oneshot_sized(UVec2::new(width, 6), bundle)
			.lines()
			.map(text_ext::display_width)
			.all(|line_width| line_width <= width as usize)
			.xpect_true();
	}

	// ── Positioning ──

	use crate::prelude::*;

	/// Render `content` into a `size` buffer with `rules` applied, returning the
	/// plain frame. Positioning, like overflow, is authored through the rule set
	/// (resolution clobbers a hand-attached style on an element subtree).
	fn positioned_frame(
		size: UVec2,
		rules: Vec<Rule>,
		content: impl Bundle,
	) -> String {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(rules);
		let root = world
			.spawn((Buffer::new(size).into_double_buffer(), content))
			.id();
		world.run_schedule(PostParseTree);
		world
			.entity_mut(root)
			.take::<DoubleBuffer>()
			.unwrap()
			.into_buffer()
			.render_plain()
	}

	/// The (col, row) of the first cell of `needle` in a plain frame.
	fn cell_of(frame: &str, needle: char) -> (usize, usize) {
		for (row, line) in frame.lines().enumerate() {
			if let Some(col) = line.find(needle) {
				return (col, row);
			}
		}
		panic!("'{needle}' not found in frame:\n{frame}");
	}

	/// `position: relative` shifts a box by its insets (x doubled, y not), while
	/// a sibling keeps its static slot.
	#[beet_core::test]
	fn relative_shifts_box_and_leaves_sibling() {
		let frame = positioned_frame(
			UVec2::new(20, 8),
			vec![
				Rule::class("rel")
					.with_value(
						style::properties::PositionProp,
						Position::Relative,
					)
					.with_value(style::properties::InsetLeft, Length::Rem(2.))
					.with_value(style::properties::InsetTop, Length::Rem(1.)),
			],
			rsx! {
				<div>
					<div class="rel">"A"</div>
					<div>"B"</div>
				</div>
			},
		);
		// A shifts right by 2rem*2 = 4 cells and down by 1 row from its static (0,0)
		cell_of(&frame, 'A').xpect_eq((4, 1));
		// B keeps its static slot on its own row (relative does not pull it up)
		let (_, b_row) = cell_of(&frame, 'B');
		(b_row >= 1).xpect_true();
	}

	/// `position: absolute` `top:0 right:0` lands at its positioned ancestor's
	/// top-right corner and leaves flow, so a following sibling occupies its old
	/// slot. (Placed top-right to avoid overlapping Y; the CSS paint order for
	/// overlapping positioned boxes is Task 06.)
	#[beet_core::test]
	fn absolute_anchors_to_positioned_ancestor() {
		let frame = positioned_frame(
			UVec2::new(20, 8),
			vec![
				Rule::class("anchor")
					.with_value(
						style::properties::PositionProp,
						Position::Relative,
					)
					.with_value(style::properties::Height, Length::Rem(5.)),
				Rule::class("abs")
					.with_value(
						style::properties::PositionProp,
						Position::Absolute,
					)
					.with_value(style::properties::InsetTop, Length::Rem(0.))
					.with_value(style::properties::InsetRight, Length::Rem(0.)),
			],
			rsx! {
				<div class="anchor">
					<div class="abs">"X"</div>
					<div>"Y"</div>
				</div>
			},
		);
		// X anchors to the ancestor's top-right padding corner (col 19 of 20)
		cell_of(&frame, 'X').xpect_eq((19, 0));
		// Y took X's old in-flow slot (the first row), since X left flow
		let (y_col, y_row) = cell_of(&frame, 'Y');
		y_col.xpect_eq(0);
		y_row.xpect_eq(0);
	}

	/// `position: fixed` lands against the viewport regardless of ancestors.
	#[beet_core::test]
	fn fixed_anchors_to_viewport_bottom_left() {
		let frame = positioned_frame(
			UVec2::new(20, 6),
			vec![
				Rule::class("fix")
					.with_value(
						style::properties::PositionProp,
						Position::Fixed,
					)
					.with_value(style::properties::InsetBottom, Length::Rem(0.))
					.with_value(style::properties::InsetLeft, Length::Rem(0.)),
			],
			rsx! {
				<div>
					<div>"top"</div>
					<div class="fix">"F"</div>
				</div>
			},
		);
		// F sits at the bottom-left of the 6-row viewport (last row, col 0)
		let (col, row) = cell_of(&frame, 'F');
		col.xpect_eq(0);
		row.xpect_eq(5);
	}

	/// Lay out `content` in a `size` buffer with `rules`, returning each tag's
	/// rect, for asserting a placement the frame alone cannot show (a cap at
	/// the port's edge reads the same as a clip).
	fn positioned_rects(
		size: UVec2,
		rules: Vec<Rule>,
		content: impl Bundle,
	) -> HashMap<String, IRect> {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(rules);
		world.spawn((Buffer::new(size).into_double_buffer(), content));
		world.run_schedule(PostParseTree);
		world
			.run_system_once(|query: Query<(&Element, &LayoutRect)>| {
				query
					.iter()
					.map(|(element, rect)| (element.tag().to_string(), rect.0))
					.collect::<HashMap<_, _>>()
			})
			.unwrap()
	}

	/// `position-try-fallbacks: flip-block`: a `top: 100%` box stays below its
	/// anchor while it fits the port, hangs from the anchor's top when only
	/// above fits, and is capped to the roomier side when neither does.
	#[beet_core::test]
	fn flip_block_fits_the_port() {
		let rules = || {
			vec![
				Rule::class("anchor").with_value(
					style::properties::PositionProp,
					Position::Relative,
				),
				Rule::class("panel")
					.with_value(
						style::properties::PositionProp,
						Position::Absolute,
					)
					.with_value(
						style::properties::InsetTop,
						Length::Percent(100.),
					)
					.with_value(style::properties::InsetLeft, Length::Rem(0.))
					.with_value(
						style::properties::PositionTryProp,
						PositionTry::FlipBlock,
					),
			]
		};
		// a one-row anchor `fillers` rows down, a panel of `rows` hanging from it
		let page = |fillers: usize, rows: &str| {
			let rows = rows.to_string();
			rsx! {
				<div>
					{(0..fillers).map(|_| rsx! { <div>"x"</div> }).collect::<Vec<_>>()}
					<section class="anchor">"A"
						<aside class="panel"><pre>{rows}</pre></aside>
					</section>
				</div>
			}
		};
		// the panel's rows as `(top, bottom)`
		let panel_rows = |size: UVec2, fillers: usize, rows: &str| {
			positioned_rects(size, rules(), page(fillers, rows))["aside"]
				.xmap(|rect| (rect.min.y, rect.max.y))
		};
		// fits below the anchor on row 4 of 8
		panel_rows(UVec2::new(10, 8), 4, "1\n2\n3").xpect_eq((5, 8));
		// only above fits: hangs from the top of the anchor on row 6
		panel_rows(UVec2::new(10, 8), 6, "1\n2\n3").xpect_eq((3, 6));
		// neither fits: two rows of room below the anchor on row 1 of 4 beat the
		// one above, so it stays below, capped to the port
		panel_rows(UVec2::new(10, 4), 1, "1\n2\n3\n4\n5").xpect_eq((2, 4));
		// neither fits: six rows above the anchor on row 6 of 8 beat the one
		// below, so it flips, capped to the port's top
		panel_rows(UVec2::new(10, 8), 6, "1\n2\n3\n4\n5\n6\n7")
			.xpect_eq((0, 6));
	}

	/// `position: sticky` `top: 0` inside a scroll container pins its laid-out rect
	/// so that, after the paint scroll translation, it stays at the scrollport top.
	///
	/// Asserted on the laid-out rect (not the painted frame): the sticky pins to
	/// `scroll_offset` rows down in layout, which the paint `-offset` translation
	/// cancels back to the scrollport top. The CSS paint order that keeps the
	/// header above the scrolled content is Task 06.
	#[beet_core::test]
	fn sticky_pins_within_scroll_container() {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("scroller")
					.with_value(style::properties::Height, Length::Rem(4.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
				Rule::class("stick")
					.with_value(
						style::properties::PositionProp,
						Position::Sticky,
					)
					.with_value(style::properties::InsetTop, Length::Rem(0.)),
			]);
		world.spawn((
			Buffer::new(UVec2::new(16, 8)).into_double_buffer(),
			rsx! {
				<div>
					<div class="scroller">
						<div class="stick">"S"</div>
						<pre>"a\nb\nc\nd\ne\nf\ng\nh"</pre>
					</div>
				</div>
			},
		));
		world.run_schedule(PostParseTree);
		// locate the sticky element by its resolved position
		let stick = world
			.query::<(Entity, &PositionStyle)>()
			.iter(&world)
			.find(|(_, p)| p.position == Position::Sticky)
			.map(|(e, _)| e)
			.unwrap();
		let scroller = world
			.query_filtered::<Entity, With<ScrollPosition>>()
			.iter(&world)
			.next()
			.unwrap();
		// before scrolling, the sticky sits at its flow position (scrollport top)
		let flow_top = world.get::<LayoutRect>(stick).unwrap().0.min.y;
		// scroll down by 3 rows
		world
			.entity_mut(scroller)
			.insert(ScrollPosition::new(IVec2::new(0, 3)));
		world.run_schedule(PostParseTree);
		// the sticky's laid-out top shifts down by the scroll amount, so the paint
		// `-offset` translation lands it back at the scrollport top (pinned).
		let pinned_top = world.get::<LayoutRect>(stick).unwrap().0.min.y;
		(pinned_top - flow_top).xpect_eq(3);
	}

	/// A box too short for its vertical padding still pads its sides: the
	/// overflowing axis falls back alone, rather than dropping every inset and
	/// painting the content over the padding corner (the `render_simple`
	/// example at a non-tty's half height).
	#[beet_core::test]
	fn short_box_keeps_horizontal_padding() {
		use crate::style::properties::Padding;
		let frame =
			Buffer::render_oneshot_plain_sized(UVec2::new(20, 4), rsx! {
				<div {inline_class![(Padding, Spacing::all(Length::Rem(2.)))]}>
					"x"
				</div>
			});
		cell_of(&frame, 'x').xpect_eq((4, 0));
	}
}
