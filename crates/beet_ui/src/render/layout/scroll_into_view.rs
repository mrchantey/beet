//! Scroll-into-view: when [`Focus`] lands on an element, its nearest scrollable
//! ancestor scrolls the minimum needed to reveal it, and on a surface that
//! [reveals its claims](RevealClaims) so does what its controls activate. A key
//! typed in a field, or moving its [`TextCaret`], reveals it again, the caret
//! alone where the field is larger than what shows it.
//!
//! The browser behavior Tab traversal depends on. Without it a page taller than
//! the terminal leaves the typist editing a control below the fold, which is the
//! single thing that makes keyboard use of a long form feel broken.

use super::*;
use crate::input::ScrollPosition;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use core::ops::Range;

/// A surface whose controls press elements of its page and never scroll it, ie
/// a board of two buttons: the elements newly [claiming](Claims) a control are
/// scrolled into view together, so what a control does is on screen.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RevealClaims;

/// ECS system: scroll a newly focused element, and the elements newly claiming
/// a control of a [`RevealClaims`] surface, into their scrollport.
///
/// Gated on `Added<Focus>` and on a key moving its caret, so a settled focus
/// never re-scrolls: someone who has deliberately scrolled away from their
/// focused field keeps their position, and only a focus *move* or typing on
/// pulls the view back. A page bound to its surface counts as a move, its focus
/// and claims having landed while it was built, on no surface.
///
/// Runs after [`layout_nodes`](super::layout_nodes), whose fresh
/// [`LayoutRect`](super::LayoutRect)s it reads, and before
/// [`clamp_scroll_positions`](super::clamp_scroll_positions), so the write is
/// settled and painted in the same frame the focus moved.
pub(crate) fn scroll_into_view(
	held: Query<(Entity, Has<Focus>), Or<(With<Focus>, With<Claims>)>>,
	focused: Query<(), Added<Focus>>,
	typed: Query<(), Changed<TextCaret>>,
	claimed: Query<(), Added<Claims>>,
	bound: Query<(), Added<SurfaceRef>>,
	revealing: Query<(), With<RevealClaims>>,
	surfaces: SurfaceQuery,
	contexts: SurfaceContexts,
	tree: RenderTreeQuery,
	// `LayoutNodeQuery` (p0) reads `ScrollPosition`, so it can't coexist with the
	// `&mut ScrollPosition` writer (p1) outside a `ParamSet`.
	mut params: ParamSet<(LayoutNodeQuery, Query<&mut ScrollPosition>)>,
) {
	if focused.is_empty()
		&& typed.is_empty()
		&& claimed.is_empty()
		&& bound.is_empty()
	{
		return;
	}
	// resolve each element against its own surface's geometry, joining those of
	// one container, then snapshot the writes (the read and write borrows can't
	// overlap). A focus move outranks the claims beside it.
	let mut revealed =
		HashMap::<Entity, (bool, IRect, SurfaceContext)>::default();
	for (entity, has_focus) in held.iter() {
		let is_bound = !bound.is_empty()
			&& tree
				.iter_ancestors_inclusive(entity)
				.any(|ancestor| bound.contains(ancestor));
		let is_typed = has_focus && typed.contains(entity);
		let is_focus =
			has_focus && (is_bound || is_typed || focused.contains(entity));
		if !is_focus && !is_bound && !claimed.contains(entity) {
			continue;
		}
		let Some(root) = surfaces.surface_of(entity) else {
			continue;
		};
		if !is_focus && !revealing.contains(root) {
			continue;
		}
		let Some(surface) = contexts.get(root) else {
			continue;
		};
		let nodes = params.p0();
		let container = scroller_of(entity, &tree, &nodes, surface);
		let (Some(container), Ok(focus_node)) =
			(container, nodes.unresolved_node(entity))
		else {
			continue;
		};
		let mut rect = focus_node.layout_rect();
		if is_typed
			&& let Ok(container) = nodes.unresolved_node(container)
			&& let Some(caret) = place_caret(
				&focus_node,
				BoxModel::from_node(&focus_node, surface).content_rect(rect),
				surface,
			) {
			let size = shown_window(&container, &nodes, surface).size();
			if rect.width() > size.x {
				(rect.min.x, rect.max.x) = (caret.rect.min.x, caret.rect.max.x);
			}
			if rect.height() > size.y {
				(rect.min.y, rect.max.y) = (caret.rect.min.y, caret.rect.max.y);
			}
		}
		revealed
			.entry(container)
			.and_modify(|(was_focus, joined, _)| {
				if is_focus && !*was_focus {
					(*was_focus, *joined) = (true, rect);
				} else if is_focus == *was_focus {
					*joined = joined.union(rect);
				}
			})
			.or_insert((is_focus, rect, surface));
	}
	let mut targets = Vec::new();
	for (container, (_, rect, surface)) in revealed {
		let nodes = params.p0();
		let Ok(node) = nodes.unresolved_node(container) else {
			continue;
		};
		let window = shown_window(&node, &nodes, surface);
		// flush against the edge reads as clipped, a character of context as a
		// deliberate stop
		let margin = surface.text.cell(1).as_ivec2();
		let delta = IVec2::new(
			axis_delta(
				rect.min.x..rect.max.x,
				window.min.x..window.max.x,
				margin.x,
			),
			axis_delta(
				rect.min.y..rect.max.y,
				window.min.y..window.max.y,
				margin.y,
			),
		);
		if delta != IVec2::ZERO {
			targets.push((
				container,
				delta,
				scroll_state(&node, &nodes, surface),
			));
		}
	}
	for (container, delta, state) in targets {
		if let Ok(mut scroll) = params.p1().get_mut(container) {
			scroll.scroll_by(delta, &state);
		}
	}
}

/// The container `entity` scrolls in, beside whether what it shows now holds
/// any of `entity`. `None` where nothing it is in scrolls.
pub(crate) fn shown_in(
	entity: Entity,
	tree: &RenderTreeQuery,
	nodes: &LayoutNodeQuery,
	surface: SurfaceContext,
) -> Option<(Entity, bool)> {
	let container = scroller_of(entity, tree, nodes, surface)?;
	let node = nodes.unresolved_node(container).ok()?;
	let rect = nodes.unresolved_node(entity).ok()?.layout_rect();
	let shown = shown_window(&node, nodes, surface).intersect(rect);
	Some((container, !shown.is_empty()))
}

/// The nearest scrollable ancestor of `entity`, excluding the element itself:
/// scrolling a focused box's own content cannot bring that box into view.
fn scroller_of(
	entity: Entity,
	tree: &RenderTreeQuery,
	nodes: &LayoutNodeQuery,
	surface: SurfaceContext,
) -> Option<Entity> {
	tree.iter_ancestors_inclusive(entity)
		.skip(1)
		.find(|ancestor| {
			scrollable_state(*ancestor, nodes, surface)
				.is_some_and(|state| state.max_offset() != IVec2::ZERO)
		})
}

/// The part of the scroll container `node` it currently shows, in the same
/// unscrolled layout space as the rects of what it holds.
fn shown_window(
	node: &LayoutNode,
	nodes: &LayoutNodeQuery,
	surface: SurfaceContext,
) -> IRect {
	let port = scrollport_rect(node, nodes, surface);
	let offset = node.scroll_offset();
	IRect::from_corners(port.min + offset, port.max + offset)
}

/// ECS system: scrolls what scrolls each [`ScrollToElement`] until the element is
/// at its top, once it is laid out.
pub(crate) fn scroll_to_element(
	asked: Populated<Entity, With<ScrollToElement>>,
	surfaces: SurfaceQuery,
	contexts: SurfaceContexts,
	tree: RenderTreeQuery,
	mut params: ParamSet<(LayoutNodeQuery, Query<&mut ScrollPosition>)>,
	mut commands: Commands,
) {
	for entity in asked.iter() {
		let Some(surface) = surfaces
			.surface_of(entity)
			.and_then(|root| contexts.get(root))
		else {
			continue;
		};
		let nodes = params.p0();
		let Ok(node) = nodes.unresolved_node(entity) else {
			continue;
		};
		let top = node.layout_rect().min.y;
		commands.entity(entity).try_remove::<ScrollToElement>();
		// what fits scrolls nowhere, whatever is asked of it
		let Some((container, start)) = tree
			.iter_ancestors_inclusive(entity)
			.skip(1)
			.filter(|ancestor| {
				scrollable_state(*ancestor, &nodes, surface)
					.is_some_and(|state| state.max_offset().y > 0)
			})
			.find_map(|container| {
				let node = nodes.unresolved_node(container).ok()?;
				let port = scrollport_rect(&node, &nodes, surface);
				Some((container, port.min.y))
			})
		else {
			continue;
		};
		if let Ok(mut scroll) = params.p1().get_mut(container) {
			scroll.offset.y = top - start;
		}
	}
}

/// The minimum scroll delta on one axis that brings `shown` into `window`, plus
/// `margin` of context where there is room for it on both sides; zero when it is
/// already visible.
///
/// Layout is unscrolled and paint translates descendants by `-offset`, so the
/// window a container currently shows is its scrollport shifted by that offset.
/// An element before the window aligns its near edge, one past it aligns its far
/// edge, and one larger than the window aligns its near edge (the first branch
/// wins). Never centered: a minimal scroll keeps the surrounding form put.
fn axis_delta(shown: Range<i32>, window: Range<i32>, margin: i32) -> i32 {
	let spare = (window.end - window.start) - (shown.end - shown.start);
	let margin = margin.min(spare / 2).max(0);
	if shown.start - margin < window.start {
		shown.start - margin - window.start
	} else if shown.end + margin > window.end {
		shown.end + margin - window.end
	} else {
		0
	}
}

#[cfg(all(test, feature = "tui"))]
mod test {
	use super::*;
	use crate::render::charcell::test_host::TestHost;
	use crate::style::Overflow;
	use bevy::math::UVec2;

	/// A viewport-height scrollport holding `count` one-row fields, each
	/// painting its own `field{i}` label, so the column overflows once `count`
	/// exceeds the eight rows on screen.
	fn field_column(count: usize) -> TestHost {
		let mut host = TestHost::sized(UVec2::new(20, 8));
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![Rule::class("form").with_value(
				style::properties::OverflowYProp,
				Overflow::Scroll,
			)]);
		host.spawn_content(rsx! {
			<div class="form">
				{(0..count)
					.map(|i| rsx! { <input {Value::str(format!("field{i}"))}/> })
					.collect::<Vec<_>>()}
			</div>
		});
		host.step();
		host
	}

	/// The vertical offset of the (single) scroll container.
	fn offset_y(host: &mut TestHost) -> i32 {
		host.app
			.world_mut()
			.query::<&ScrollPosition>()
			.iter(host.app.world())
			.map(|scroll| scroll.offset.y)
			.max()
			.unwrap()
	}

	/// Tab scrolls the focused control into view: a column of fields taller than
	/// its scrollport keeps the focused one on screen, instead of leaving the
	/// typist editing a field below the fold.
	#[beet_core::test]
	fn tab_scrolls_focus_into_view() {
		let mut host = field_column(20);
		// premise: the last field starts below the fold.
		host.frame_plain().xnot().xpect_contains("field19");

		// Tab to it; each press reveals the newly focused field.
		for _ in 0..20 {
			host.send_input(b"\t");
			host.step();
		}
		host.frame_plain().xpect_contains("field19");
		// the view moved the minimum needed, so the field sits at the bottom of
		// the scrollport rather than centered or pinned to the top.
		host.frame_plain().xnot().xpect_contains("field0");
	}

	/// What is scrolled to is at the top of its scrollport, and at its end where
	/// too little follows it.
	#[beet_core::test]
	fn scrolls_an_element_to_the_top() {
		let mut host = field_column(20);
		let mut fields = host
			.app
			.world_mut()
			.query_filtered::<(Entity, &Value), With<Focusable>>()
			.iter(host.app.world())
			.map(|(entity, value)| (value.to_string(), entity))
			.collect::<HashMap<_, _>>();
		for (field, offset) in [("field5", 5), ("field18", 12), ("field0", 0)] {
			let field = fields.remove(field).unwrap();
			host.app
				.world_mut()
				.entity_mut(field)
				.insert(ScrollToElement);
			host.step();
			offset_y(&mut host).xpect_eq(offset);
			host.app
				.world()
				.entity(field)
				.contains::<ScrollToElement>()
				.xpect_false();
		}
	}

	/// A field focused while its page is built, bound to no surface until a
	/// later frame, is scrolled into view as the page is bound.
	#[beet_core::test]
	fn focus_of_an_unbound_page_scrolls_as_it_is_bound() {
		let mut host = TestHost::sized(UVec2::new(20, 8));
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("form")
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					)
					.with_value(
						style::properties::Height,
						style::Length::ViewportHeight(100.),
					),
			]);
		let page = host
			.app
			.world_mut()
			.spawn(rsx! {
				<div class="form">
					{(0..20)
						.map(|i| rsx! { <input {Value::str(format!("field{i}"))}/> })
						.collect::<Vec<_>>()}
				</div>
			})
			.flush();
		let world = host.app.world_mut();
		let last = world
			.query::<(Entity, &Value)>()
			.iter(world)
			.find(|(_, value)| **value == Value::str("field19"))
			.map(|(entity, _)| entity)
			.unwrap();
		world.entity_mut(last).insert(Focus);
		// the frames the page is still being built for
		host.step();
		host.step();
		host.frame_plain().xnot().xpect_contains("field");

		let surface = host.host;
		host.app
			.world_mut()
			.entity_mut(page)
			.insert(SurfaceRef(surface));
		host.app
			.world_mut()
			.spawn((ChildOf(surface), Portal::new(page)));
		host.step();
		host.frame_plain().xpect_contains("field19");
	}

	/// A focus move within the visible window scrolls nothing: the minimum is
	/// zero, so stepping back to a neighbour already on screen leaves the form
	/// exactly where it is rather than re-aligning or centring it.
	#[beet_core::test]
	fn visible_focus_does_not_scroll() {
		let mut host = field_column(20);
		// tab into the middle of the column, leaving the container scrolled well
		// short of its end (where a clamp would mask an over-scroll).
		for _ in 0..11 {
			host.send_input(b"\t");
			host.step();
		}
		let scrolled = offset_y(&mut host);
		(scrolled > 0).xpect_true();

		// Shift+Tab to the previous field, which is already on screen.
		host.send_input(b"\x1b[Z");
		host.step();
		offset_y(&mut host).xpect_eq(scrolled);
	}
}
