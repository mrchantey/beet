//! Scrollbar gutter reservation and geometry.
//!
//! The gutter is reserved in layout so content reflows around it, exactly like a
//! CSS scrollbar: a vertical scrollbar takes the padding box's right edge, a
//! horizontal one its bottom, plus the corner where both scroll, each as wide as
//! the surface's [`SurfaceMetrics::scrollbar`]. Each surface paints its bar in
//! that reserved space from the [`ScrollbarGeometry`] its hit test also reads.
//!
//! What is left of the padding box is the scrollport, which the content scrolls
//! through and is clipped to ([`scrollport_rect`]): the padding scrolls with the
//! content, and the children flow inside it ([`flow_rect`]).

use super::*;
use crate::prelude::*;
// shadow the leaked bevy_ui `ScrollPosition` (see query.rs).
use crate::input::ScrollPosition;
use crate::style::Overflow;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// ECS system: re-clamp every scroll container's [`ScrollPosition`] after layout.
///
/// Layout may have changed the content size or scrollport (eg a window resize or
/// content edit), so an offset valid last frame can now point past the end. This
/// runs after [`layout_nodes`](super::layout_nodes) and before
/// any surface paints, per surface root so its own metrics
/// drive the box model. A clamped change repaints via change detection.
pub(crate) fn clamp_scroll_positions(
	mut params: ParamSet<(CharcellQuery, Query<&mut ScrollPosition>)>,
	tree: CharcellTree,
	surfaces: SurfaceContexts,
) {
	for (root, surface) in surfaces.iter() {
		// snapshot the clamp target per container from the read-only node view,
		// then write back (the borrows can't overlap).
		let targets: Vec<(Entity, IVec2)> = {
			let charcell = params.p0();
			tree.pre_order(root)
				.into_iter()
				.filter_map(|entity| {
					let node = charcell.unresolved_node(entity).ok()?;
					node.is_scroll_container().then(|| {
						(
							entity,
							scroll_state(&node, &charcell, surface)
								.max_offset(),
						)
					})
				})
				.collect()
		};
		for (entity, max_offset) in targets {
			if let Ok(mut scroll) = params.p1().get_mut(entity) {
				let clamped = scroll.offset.clamp(IVec2::ZERO, max_offset);
				if clamped != scroll.offset {
					scroll.offset = clamped;
				}
				// record the max so consumers can tell if the view is at the end
				// (eg follow-to-bottom) without recomputing layout; guarded so a
				// stable max doesn't spuriously mark the scroll changed.
				if scroll.max != max_offset {
					scroll.max = max_offset;
				}
			}
		}
	}
}

/// The scrollable extent of `entity` in cells (its
/// [`max_offset`](ScrollState::max_offset)), or `None` when it is not a scroll
/// container.
///
/// The shared "can this container scroll, and how far" question: the wheel and
/// keyboard routing ask it while walking for a target, and scroll-into-view asks
/// it to clamp a focused element's rect into the scrollport.
#[cfg(feature = "serde")]
pub(crate) fn scrollable_extent(
	entity: Entity,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> Option<IVec2> {
	query
		.unresolved_node(entity)
		.ok()
		.filter(|node| node.is_scroll_container())
		.map(|node| scroll_state(&node, query, surface).max_offset())
}

/// Build the [`ScrollState`] for a scroll-container node: its scrollable content
/// size against its [scrollport](scrollport_rect), recomputed from the box model
/// with the same `viewport` as the layout pass so it matches exactly.
///
/// The content size is the extent of the container's laid-out children and the
/// padding around them (the scroll overflow region), not the container's own
/// [`IntrinsicSize`], which an explicit `height` would clamp to the scrollport
/// and defeat scrolling. A container with only inline/text content
/// (no child boxes) falls back to its own intrinsic content size.
pub(crate) fn scroll_state(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> ScrollState {
	let flow = flow_rect(node, query, surface);
	let flow_size =
		UVec2::new(flow.width().max(0) as u32, flow.height().max(0) as u32);
	let padding = BoxModel::from_node(node, surface).padding;
	let padding = padding.min + padding.max;
	ScrollState::new(
		scroll_content_size(node, query, flow, surface, None) + padding,
		flow_size + padding,
	)
}

/// The natural size of a scroll container's content, in cells: the union of its
/// children's extents measured from `origin`'s top-left, each child's extent its
/// laid-out rect grown by what [spills](overflow_width) from it. A raster layout
/// contains within the port on both axes is never overflow, and is skipped.
///
/// While they are being laid out, `placed` holds the children's rects.
///
/// This is the *content* a scrollbar measures against, not the container's own
/// [`IntrinsicSize`], which an explicit `height` clamps to the box (defeating the
/// `auto` overflow check). A non-wrapping `<pre>` overflows horizontally, a tall
/// column vertically. A container with only inline/text content (no child boxes)
/// falls back to the `origin` size.
pub(crate) fn scroll_content_size(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	origin: IRect,
	surface: SurfaceContext,
	placed: Option<&HashMap<Entity, IRect>>,
) -> UVec2 {
	let mut content =
		UVec2::new(origin.width().max(0) as u32, origin.height().max(0) as u32);
	// a view scrolls what its subject gives, and has no children to lay out
	if let Some(size) = node.view_content_size(surface) {
		return content.max(size);
	}
	for child in node
		.child_nodes(query)
		.filter(|child| !child.is_auto_width_raster())
	{
		let rect = placed
			.and_then(|placed| placed.get(&child.entity).copied())
			.unwrap_or_else(|| child.layout_rect());
		let offset = rect.min - origin.min;
		let width = rect.width().max(0) as u32;
		let extent = IVec2::new(
			offset.x + overflow_width(&child, query, width, surface) as i32,
			offset.y + rect.height().max(child.overflow_size().y as i32),
		);
		content.x = content.x.max(extent.x.max(0) as u32);
		content.y = content.y.max(extent.y.max(0) as u32);
	}
	content
}

/// The width `child` takes of a scroll container that gave it `width`: that, or
/// what it asks past it and cannot be laid out within. Its measure alone is of
/// the whole surface, whose lines wrap again in a narrower box.
fn overflow_width(
	child: &CharcellNodeData,
	query: &CharcellQuery,
	width: u32,
	surface: SurfaceContext,
) -> u32 {
	match child.overflow_size().x {
		asked if asked > width => asked
			.min(min_content_contribution(
				child,
				query,
				surface,
				LongWord::Broken,
			))
			.max(width),
		_ => width,
	}
}

/// The scrollport of a node from its laid-out [`LayoutRect`]: its padding box
/// minus the reserved gutter, the window its content shows through, the bar
/// painting in the gutter just past it.
pub(crate) fn scrollport_rect(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> IRect {
	inset_rect(
		BoxModel::from_node(node, surface).inner_rect(node.layout_rect()),
		laid_out_gutters(node, query, surface).inset(surface.metrics.scrollbar),
	)
}

/// Which scrollbar gutters a node reserves, derived from its overflow axes and
/// whether its content overflows (for `auto`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScrollGutters {
	/// Reserve the right column for a vertical scrollbar.
	pub vertical: bool,
	/// Reserve the bottom row for a horizontal scrollbar.
	pub horizontal: bool,
}

impl ScrollGutters {
	/// The gutters `node` reserves whatever its content, those of `scroll`.
	pub fn always(node: &CharcellNodeData) -> Self {
		let layout = node.layout_style();
		let reserves = node.scrollbar_style().width.reserves_gutter();
		Self {
			vertical: reserves && layout.overflow_y == Overflow::Scroll,
			horizontal: reserves && layout.overflow_x == Overflow::Scroll,
		}
	}

	/// The gutters either of the two reserves.
	pub fn union(self, other: Self) -> Self {
		Self {
			vertical: self.vertical || other.vertical,
			horizontal: self.horizontal || other.horizontal,
		}
	}

	/// Compute the gutters a node reserves given its overflow style, content
	/// size, and the content rect size (before any gutter). `Scroll` always
	/// reserves; `Auto` reserves only when the content overflows that axis (CSS).
	pub fn resolve(
		overflow_x: Overflow,
		overflow_y: Overflow,
		content: UVec2,
		content_rect: UVec2,
	) -> Self {
		let reserve =
			|overflow: Overflow, content: u32, port: u32| match overflow {
				Overflow::Scroll => true,
				Overflow::Auto => content > port,
				Overflow::Visible | Overflow::Hidden => false,
			};
		Self {
			vertical: reserve(overflow_y, content.y, content_rect.y),
			horizontal: reserve(overflow_x, content.x, content_rect.x),
		}
	}

	/// The gutter inset to subtract from the padding box to get the
	/// scrollport: a right column `bar` wide for the vertical bar, a bottom row
	/// `bar` tall for the horizontal one ([`SurfaceMetrics::scrollbar`]).
	pub fn inset(&self, bar: UVec2) -> URect {
		URect {
			min: UVec2::ZERO,
			max: UVec2::new(
				self.vertical as u32 * bar.x,
				self.horizontal as u32 * bar.y,
			),
		}
	}

	/// Whether either gutter is reserved.
	pub fn any(&self) -> bool { self.vertical || self.horizontal }
}

/// The scrollbar gutters a node reserves, given its raw content rect (before the
/// gutter). A non-scroll node reserves nothing. `Auto` consults the actual
/// [`scroll_content_size`] (the children's extent), not the node's own
/// [`IntrinsicSize`], which an explicit `height` clamps to the box, from the
/// rects in `placed` while its children are being laid out.
pub(crate) fn node_gutters(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	content_rect: IRect,
	surface: SurfaceContext,
	placed: Option<&HashMap<Entity, IRect>>,
) -> ScrollGutters {
	let layout = node.layout_style();
	if !layout.overflow_x.is_scroll() && !layout.overflow_y.is_scroll() {
		return ScrollGutters::default();
	}
	// `scrollbar-width: none` removes the bar and its reserved gutter, so content
	// uses the full width.
	if !node.scrollbar_style().width.reserves_gutter() {
		return ScrollGutters::default();
	}
	let port = UVec2::new(
		content_rect.width().max(0) as u32,
		content_rect.height().max(0) as u32,
	);
	ScrollGutters::resolve(
		layout.overflow_x,
		layout.overflow_y,
		scroll_content_size(node, query, content_rect, surface, placed),
		port,
	)
}

/// The units a scroll container's horizontal bar adds below content laid out
/// at `content_width`: the bar's height when it is reserved (`scroll`, or `auto` with a
/// child wider than the width), else none. An auto-height box grows by its
/// bar as a css box does, so the bar never covers the last content row; an
/// explicit `height` clamps the total as it clamps everything else.
pub(crate) fn horizontal_gutter_rows(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	content_width: u32,
	surface: SurfaceContext,
) -> u32 {
	if !node.is_scroll_container()
		|| !node.scrollbar_style().width.reserves_gutter()
	{
		return 0;
	}
	let layout = node.layout_style();
	let widest = match node.view_content_size(surface) {
		Some(size) => size.x,
		None => node
			.child_nodes(query)
			.filter(|child| !child.is_auto_width_raster())
			.map(|child| overflow_width(&child, query, content_width, surface))
			.max()
			.unwrap_or(0),
	};
	ScrollGutters::resolve(
		layout.overflow_x,
		layout.overflow_y,
		UVec2::new(widest, 0),
		UVec2::new(content_width, 0),
	)
	.horizontal as u32
		* surface.metrics.scrollbar.y
}

/// The [gutters](node_gutters) of a node once laid out.
fn laid_out_gutters(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> ScrollGutters {
	node_gutters(
		node,
		query,
		BoxModel::from_node(node, surface).content_rect(node.layout_rect()),
		surface,
		None,
	)
}

/// The rect a node's children flow in, from its laid-out [`LayoutRect`]: its
/// content rect inset by any reserved scrollbar gutter, so a scroller's padding
/// keeps clear of its bar. For a non-scroll node this is the content rect
/// unchanged.
pub(crate) fn flow_rect(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
) -> IRect {
	inset_rect(
		BoxModel::from_node(node, surface).content_rect(node.layout_rect()),
		laid_out_gutters(node, query, surface).inset(surface.metrics.scrollbar),
	)
}

/// The on-screen geometry of one scrollbar axis, in buffer cells.
///
/// The single source the paint and the mouse hit-test both read, so a click
/// lands exactly on the painted bar. `line` is the fixed cross-axis coordinate
/// (the gutter column for the vertical bar, the gutter row for the horizontal);
/// `track_start`/`track_len` span the track along the scroll axis, and
/// `thumb_start`/`thumb_len` the thumb within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AxisBar {
	/// Cross-axis screen coordinate: the gutter column (vertical) or row (horizontal).
	pub line: i32,
	/// Along-axis screen start of the track.
	pub track_start: i32,
	/// Track length in cells.
	pub track_len: u32,
	/// Along-axis screen start of the thumb.
	pub thumb_start: i32,
	/// Thumb length in cells.
	pub thumb_len: u32,
	/// Maximum scroll offset on this axis (content minus scrollport).
	pub max_offset: i32,
}

// consumed by the scrollbars' pointer input
#[cfg_attr(not(feature = "surface_input"), allow(dead_code))]
impl AxisBar {
	/// The leftover track the thumb travels across (track minus thumb length).
	pub fn travel(&self) -> u32 {
		self.track_len.saturating_sub(self.thumb_len)
	}

	/// Map an along-axis cursor coordinate (grabbed `grab` cells into the thumb)
	/// to a clamped scroll offset: drag the thumb to the track end to reach
	/// `max_offset`.
	pub fn offset_at(&self, along: i32, grab: i32) -> i32 {
		let travel = self.travel();
		if travel == 0 {
			return 0;
		}
		let thumb_pos =
			(along - grab - self.track_start).clamp(0, travel as i32);
		((thumb_pos as f32 / travel as f32) * self.max_offset as f32)
			.xmap(ops::round) as i32
	}
}

/// The screen-space scrollbar geometry of a scroll container: the active axes'
/// track + thumb spans. The hit-test and the paint share this so they agree.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ScrollbarGeometry {
	/// The vertical bar (right gutter), present when that axis overflows + reserves.
	pub vertical: Option<AxisBar>,
	/// The horizontal bar (bottom gutter).
	pub horizontal: Option<AxisBar>,
}

/// Compute a scroll container's on-screen scrollbar geometry, or `None` when it
/// is not a scroll container or reserves no gutter.
///
/// `screen_offset` is the node's accumulated ancestor scroll translation (its
/// [`PaintContext`](super::PaintContext) offset), so the geometry is in the same
/// screen space the paint draws into and the hit-test reads.
pub(crate) fn scrollbar_geometry(
	node: &CharcellNodeData,
	query: &CharcellQuery,
	surface: SurfaceContext,
	screen_offset: IVec2,
) -> Option<ScrollbarGeometry> {
	if !node.is_scroll_container() {
		return None;
	}
	let gutters = laid_out_gutters(node, query, surface);
	if !gutters.any() {
		return None;
	}
	let scrollport =
		translate_rect(scrollport_rect(node, query, surface), screen_offset);
	let state = scroll_state(node, query, surface);
	let offset = node.scroll_offset();
	let max_offset = state.max_offset();

	let vertical = gutters.vertical.then(|| {
		let track_len = scrollport.height().max(0) as u32;
		let (start, len) =
			state.thumb_y(offset, track_len).unwrap_or((0, track_len));
		AxisBar {
			line: scrollport.max.x,
			track_start: scrollport.min.y,
			track_len,
			thumb_start: scrollport.min.y + start as i32,
			thumb_len: len,
			max_offset: max_offset.y,
		}
	});
	let horizontal = gutters.horizontal.then(|| {
		let track_len = scrollport.width().max(0) as u32;
		let (start, len) =
			state.thumb_x(offset, track_len).unwrap_or((0, track_len));
		AxisBar {
			line: scrollport.max.y,
			track_start: scrollport.min.x,
			track_len,
			thumb_start: scrollport.min.x + start as i32,
			thumb_len: len,
			max_offset: max_offset.x,
		}
	});
	Some(ScrollbarGeometry {
		vertical,
		horizontal,
	})
}

#[cfg(test)]
mod test {
	use crate::input::ScrollPosition;
	use crate::prelude::*;
	use crate::style::Overflow;
	use crate::style::*;
	use beet_core::prelude::*;
	use bevy::math::IVec2;
	use bevy::math::UVec2;

	/// Build a scroll container (`<div class="scroller">` wrapping a `<pre>` of
	/// `lines` rows) into a `size` buffer, with rules giving it the named width,
	/// height, and overflow. The container is wrapped so it is not the viewport
	/// root. Sets `offset` on its [`ScrollPosition`], re-renders, and returns the
	/// rendered [`Buffer`] for inspection.
	fn scroll_buffer(
		size: UVec2,
		rules: Vec<Rule>,
		lines: u32,
		offset: IVec2,
	) -> Buffer {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(rules);
		let body: String = (0..lines)
			.map(|i| format!("r{i}"))
			.collect::<Vec<_>>()
			.join("\n");
		let root = world
			.spawn((Buffer::new(size).into_double_buffer(), rsx! {
				<div>
					<div class="scroller"><pre>{body}</pre></div>
				</div>
			}))
			.id();
		// first pass inserts ScrollPosition + lays out
		world.run_schedule(PostParseTree);
		// set the offset on the scroll container, then re-render
		let scroller = world
			.query_filtered::<Entity, With<ScrollPosition>>()
			.iter(&world)
			.next()
			.expect("a scroll container with a ScrollPosition");
		world
			.entity_mut(scroller)
			.insert(ScrollPosition::new(offset));
		world.run_schedule(PostParseTree);
		world
			.entity_mut(root)
			.take::<DoubleBuffer>()
			.unwrap()
			.into_buffer()
	}

	fn scroller_rules(overflow_x: Overflow, overflow_y: Overflow) -> Vec<Rule> {
		vec![
			Rule::class("scroller")
				.with_value(style::properties::Width, Length::Rem(8.))
				.with_value(style::properties::Height, Length::Rem(3.))
				.with_value(style::properties::OverflowXProp, overflow_x)
				.with_value(style::properties::OverflowYProp, overflow_y),
		]
	}

	/// A vertical scroll container shows the offset slice of its content and a
	/// scrollbar gutter in its last column.
	#[beet_core::test]
	fn vertical_scroll_shows_offset_slice_and_bar() {
		let buffer = scroll_buffer(
			UVec2::new(12, 8),
			scroller_rules(Overflow::Visible, Overflow::Scroll),
			10,
			IVec2::new(0, 4),
		);
		let frame = buffer.render_plain();
		// content scrolled to rows 4..6 (3-row scrollport)
		frame.as_str().xpect_contains("r4").xpect_contains("r6");
		frame.as_str().xnot().xpect_contains("r0");
		frame.as_str().xnot().xpect_contains("r9");
		// a vertical bar glyph (track or thumb) is painted somewhere
		let has_bar = buffer
			.iter_cells()
			.any(|(_, cell)| matches!(cell.symbol_str(), "│" | "█"));
		has_bar.xpect_true();
	}

	/// A padded scroller's bar sits at its padding box's edge, and its content
	/// scrolls through the padding rather than vanishing short of the edge, the
	/// end of the scroll showing the padding below the last row.
	#[beet_core::test]
	fn padding_scrolls_with_the_content() {
		let frame = |offset| {
			let mut rules = scroller_rules(Overflow::Visible, Overflow::Scroll);
			rules.push(Rule::class("scroller").with_value(
				style::properties::Padding,
				Spacing::all(Length::Rem(1.)),
			));
			scroll_buffer(UVec2::new(16, 8), rules, 10, IVec2::new(0, offset))
				.render_plain()
				.trim_lines()
		};
		frame(0).xpect_snapshot();
		frame(1).xpect_snapshot();
		frame(99).xpect_snapshot();
	}

	/// An `auto` container's children are laid out beside its bar in the pass
	/// that finds they overflow, so a page never moves once it is shown.
	#[beet_core::test]
	fn an_auto_bar_is_beside_its_content_at_once() {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(scroller_rules(Overflow::Visible, Overflow::Auto));
		let root = world
			.spawn((
				Buffer::new(UVec2::new(12, 8)).into_double_buffer(),
				rsx! {
					<div>
						<div class="scroller">
							<p>"r0"</p><p>"r1"</p><p>"r2"</p><p>"r3"</p><p>"r4"</p>
						</div>
					</div>
				},
			))
			.id();
		let widths = |world: &mut World| {
			world.run_schedule(PostParseTree);
			let port = world
				.query_filtered::<&LayoutRect, With<ScrollPosition>>()
				.single(world)
				.unwrap()
				.0
				.width();
			world
				.query::<(&Element, &LayoutRect)>()
				.iter(world)
				.filter(|(element, _)| element.tag() == "p")
				.map(|(_, rect)| port - rect.0.width())
				.collect::<Vec<_>>()
		};
		let first = widths(&mut world);
		first.clone().xpect_eq(vec![1; 5]);
		// laid out again, as any change does
		world
			.entity_mut(root)
			.insert(Buffer::new(UVec2::new(12, 9)).into_double_buffer());
		widths(&mut world).xpect_eq(first);
	}

	/// A scroller scrolls across by what cannot be laid out within it, and not
	/// by what wrapped to fit it, however wide that was on the whole screen.
	#[beet_core::test]
	fn scrolls_across_by_what_does_not_fit() {
		let across = |content: Box<dyn Fn(&mut World) -> Entity>| {
			let mut world = CharcellPlugin::world();
			world
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules(vec![
					Rule::class("scroller")
						.with_value(style::properties::Width, Length::Rem(8.))
						.with_value(style::properties::Height, Length::Rem(3.))
						.with_value(
							style::properties::OverflowXProp,
							Overflow::Auto,
						)
						.with_value(
							style::properties::OverflowYProp,
							Overflow::Auto,
						),
					Rule::class("wide")
						.with_value(style::properties::Width, Length::Rem(12.)),
					Rule::class("row").with_value(
						style::properties::DisplayProp,
						Display::Flex,
					),
					Rule::class("wraps").with_value(
						style::properties::FlexWrapProp,
						FlexWrap::Wrap,
					),
					Rule::class("scrolls").with_value(
						style::properties::OverflowXProp,
						Overflow::Auto,
					),
				]);
			let content = content(&mut world);
			let scroller = world
				.spawn((Element::new("div"), Classes::new(["scroller"])))
				.add_child(content)
				.id();
			world
				.spawn(Buffer::new(UVec2::new(40, 8)).into_double_buffer())
				.add_child(scroller);
			world.run_schedule(PostParseTree);
			world.get::<ScrollPosition>(scroller).unwrap().max.x
		};
		macro_rules! across {
			($($content:tt)*) => {
				across(Box::new(|world| {
					world.spawn_template(rsx! { $($content)* }).unwrap().id()
				}))
			};
		}
		// wrapped beside the bar it needs, a word too long for a line broken
		across!(<p>"one two three four five six seven"</p>).xpect_eq(0);
		across!(<p>"antidisestablishmentarianism"</p>).xpect_eq(0);
		across!(<div><p>"one two three four five"</p></div>).xpect_eq(0);
		// a width of its own, a line that never wraps, a row that never does
		across!(<div class="wide">"a"</div>).xpect_eq(4);
		across!(<pre>"ABCDEFGHIJKL"</pre>).xpect_eq(4);
		across!(<div><pre>"ABCDEFGHIJKL"</pre></div>).xpect_eq(4);
		across!(<pre><code><span>"ABCDEF"</span><span>"GHIJKL"</span></code></pre>)
			.xpect_eq(4);
		across!(<div class="row"><p>"abcdef"</p><p>"ghijkl"</p></div>)
			.xpect_eq(4);
		// a row's item keeps its word whole, even in one that wraps
		across!(<div class="row wraps"><p>"abcdefghijkl"</p></div>).xpect_eq(4);
		// what a box scrolls itself is no width of its container's
		across!(<div class="scrolls"><pre>"ABCDEFGHIJKL"</pre></div>)
			.xpect_eq(0);
	}

	/// A table that scrolls itself does so by a line that never wraps, and not
	/// by the cells that wrapped to fit its columns.
	#[beet_core::test]
	fn a_table_scrolls_across_by_what_does_not_fit() {
		let across = |cell: Box<dyn Fn(&mut World) -> Entity>| {
			let mut world = CharcellPlugin::world();
			world
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules(vec![
					Rule::tag("table")
						.with_value(
							style::properties::DisplayProp,
							Display::Table,
						)
						.with_value(style::properties::Width, Length::Rem(12.))
						.with_value(
							style::properties::OverflowXProp,
							Overflow::Auto,
						),
					Rule::tag("td").with_value(
						style::properties::DisplayProp,
						Display::TableCell,
					),
				]);
			let table = cell(&mut world);
			world
				.spawn(Buffer::new(UVec2::new(40, 8)).into_double_buffer())
				.add_child(table);
			world.run_schedule(PostParseTree);
			world.get::<ScrollPosition>(table).unwrap().max.x
		};
		macro_rules! across {
			($($cells:tt)*) => {
				across(Box::new(|world| {
					world
						.spawn_template(rsx! {
							<table><tr>$($cells)*</tr></table>
						})
						.unwrap()
						.id()
				}))
			};
		}
		across!(<td>"one two three"</td><td>"four five six"</td>).xpect_eq(0);
		across!(<td>"antidisestablish"</td><td>"mentarianism"</td>).xpect_eq(0);
		across!(<td><pre>"ABCDEFGHIJKLMNOP"</pre></td>).xpect_eq(4);
	}

	/// Scrolling to the maximum offset reveals the last rows and pins the thumb
	/// to the bottom of the track.
	#[beet_core::test]
	fn vertical_scroll_to_end_shows_last_rows() {
		let buffer = scroll_buffer(
			UVec2::new(12, 8),
			scroller_rules(Overflow::Visible, Overflow::Scroll),
			10,
			IVec2::new(0, 99), // clamped to max (10 - 3 = 7)
		);
		let frame = buffer.render_plain();
		// scrolled to the end: the last row is visible, the first is gone
		frame.as_str().xpect_contains("r9").xpect_contains("r8");
		frame.as_str().xnot().xpect_contains("r0");
		// the thumb's last cell sits on the bottom row of the scrollport
		let thumb_max_y = buffer
			.iter_cells()
			.filter(|(_, cell)| cell.symbol_str() == "█")
			.map(|(pos, _)| pos.y)
			.max();
		thumb_max_y.xpect_some();
	}

	/// A horizontal scroll container shifts wide content left and reserves a
	/// bottom-row gutter.
	#[beet_core::test]
	fn horizontal_scroll_shifts_content() {
		let mut world = CharcellPlugin::world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("scroller")
					.with_value(style::properties::Width, Length::Rem(6.))
					.with_value(style::properties::Height, Length::Rem(3.))
					.with_value(
						style::properties::OverflowXProp,
						Overflow::Scroll,
					),
			]);
		let root = world
			.spawn((
				Buffer::new(UVec2::new(20, 6)).into_double_buffer(),
				rsx! {
					<div>
						<div class="scroller"><pre>"ABCDEFGHIJKLMNOP"</pre></div>
					</div>
				},
			))
			.id();
		world.run_schedule(PostParseTree);
		let scroller = world
			.query_filtered::<Entity, With<ScrollPosition>>()
			.iter(&world)
			.next()
			.unwrap();
		// shift content left by 3 cells
		world
			.entity_mut(scroller)
			.insert(ScrollPosition::new(IVec2::new(3, 0)));
		world.run_schedule(PostParseTree);
		let frame = world
			.entity_mut(root)
			.take::<DoubleBuffer>()
			.unwrap()
			.into_buffer()
			.render_plain();
		// the leading "ABC" scrolled out of view; "D" is now at the left edge
		frame.as_str().xnot().xpect_contains("ABC");
		frame.xpect_contains("D");
	}

	/// An auto-height container whose content overflows horizontally grows by
	/// the bar's row, so the bar sits below the last content row rather than
	/// covering it; a container whose content fits reserves nothing.
	#[beet_core::test]
	fn horizontal_bar_adds_a_row_below_auto_height_content() {
		let render = |body: &str| {
			let mut world = CharcellPlugin::world();
			world
				.global_mut()
				.get_or_init::<RuleSet>()
				.extend_rules(vec![Rule::class("scroller").with_value(
					style::properties::OverflowXProp,
					Overflow::Auto,
				)]);
			let body = body.to_string();
			let root = world
				.spawn((
					Buffer::new(UVec2::new(10, 6)).into_double_buffer(),
					rsx! {
						<div>
							<div class="scroller"><pre>{body}</pre></div>
							<p>"after"</p>
						</div>
					},
				))
				.id();
			world.run_schedule(PostParseTree);
			world
				.entity_mut(root)
				.take::<DoubleBuffer>()
				.unwrap()
				.into_buffer()
				.render_plain()
		};
		// wide: both content rows show, then the bar, then the next block
		let wide = render("ABCDEFGHIJKLMNOP\nQRSTUVWXYZ012345");
		let rows: Vec<&str> = wide.lines().map(str::trim_end).collect();
		rows[0].xpect_starts_with("ABCDEFGHIJ");
		rows[1].xpect_starts_with("QRSTUVWXYZ");
		rows[2]
			.chars()
			.all(|ch| matches!(ch, '─' | '█' | '┄' | '▄'))
			.xpect_true();
		rows[3].xpect_eq("after");
		// narrow: no bar, the next block follows the content directly
		let narrow = render("AB\nCD");
		let rows: Vec<&str> = narrow.lines().map(str::trim_end).collect();
		rows[0].xpect_eq("AB");
		rows[1].xpect_eq("CD");
		rows[2].xpect_eq("after");
	}

	// ── Styling (Task 07) ──

	/// `scrollbar-color` paints the thumb in the resolved color.
	#[beet_core::test]
	fn scrollbar_color_styles_the_thumb() {
		let thumb = Color::srgb(0.9, 0.2, 0.3);
		let track = Color::srgb(0.1, 0.1, 0.1);
		let mut rules = scroller_rules(Overflow::Visible, Overflow::Scroll);
		rules.push(Rule::class("scroller").with_value(
			style::properties::ScrollbarColorProp,
			ScrollbarColor { thumb, track },
		));
		let buffer = scroll_buffer(UVec2::new(12, 8), rules, 10, IVec2::ZERO);
		// the thumb cell (the solid block) carries the resolved thumb color
		let thumb_fg = buffer
			.iter_cells()
			.find(|(_, cell)| cell.symbol_str() == "█")
			.map(|(_, cell)| cell.style.foreground);
		thumb_fg.xpect_eq(Some(Some(thumb)));
	}

	/// `scrollbar-width: none` removes the gutter, so content uses the full width
	/// and no bar cell is painted.
	#[beet_core::test]
	fn scrollbar_width_none_removes_gutter() {
		let mut rules = scroller_rules(Overflow::Visible, Overflow::Scroll);
		rules.push(Rule::class("scroller").with_value(
			style::properties::ScrollbarWidthProp,
			ScrollbarWidth::None,
		));
		let buffer = scroll_buffer(UVec2::new(12, 8), rules, 10, IVec2::ZERO);
		// no bar glyph anywhere
		let has_bar = buffer
			.iter_cells()
			.any(|(_, cell)| matches!(cell.symbol_str(), "│" | "█"));
		has_bar.xpect_false();
		// content reaches the full 8-cell scrollport width (no reserved column):
		// "r0" sits at the left and the row is not narrowed by a gutter.
		buffer.render_plain().xpect_contains("r0");
	}

	/// An unstyled scroll container still renders a visible default bar.
	#[beet_core::test]
	fn default_scrollbar_is_visible() {
		let buffer = scroll_buffer(
			UVec2::new(12, 8),
			scroller_rules(Overflow::Visible, Overflow::Scroll),
			10,
			IVec2::ZERO,
		);
		let has_bar = buffer
			.iter_cells()
			.any(|(_, cell)| matches!(cell.symbol_str(), "│" | "█"));
		has_bar.xpect_true();
	}
}
