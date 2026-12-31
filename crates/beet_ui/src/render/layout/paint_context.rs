//! Where each node paints: the clip it draws within and the scroll
//! translation applied to its rects, read by every surface's paint and by
//! hit testing alike.
use super::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;

/// The paint context handed to each node: the clip it draws within and the
/// accumulated scroll translation applied to its rects. Reused by the hit-test
/// so a cursor maps through the same transform the paint applied.
#[derive(Clone, Copy)]
pub(crate) struct PaintContext {
	pub clip: Clip,
	/// Accumulated translation from ancestor scroll containers, applied to this
	/// node's own box (its descendants additionally shift by this node's offset).
	pub offset: IVec2,
}

impl Default for PaintContext {
	fn default() -> Self {
		Self {
			clip: Clip::NONE,
			offset: IVec2::ZERO,
		}
	}
}

/// The [`PaintContext`] each node paints with, computed top-down.
///
/// The root paints within the full viewport ([`Clip::NONE`]) at zero offset. A
/// node whose [`LayoutStyle::clips`] narrows the clip handed to its descendants:
/// to its scrollport for a scroll container (so content does not paint under the
/// bar), or to its padding box ([`BoxModel::inner_rect`]) for plain
/// `overflow:hidden`. A scroll container additionally shifts its descendants by
/// `-offset`. (CSS promotes a lone `visible` axis to `auto` when the other
/// clips, so clipping either axis clips both.)
pub(crate) fn resolve_contexts(
	root: Entity,
	ordered: &[Entity],
	query: &LayoutNodeQuery,
	tree: &LayoutTree,
	surface: SurfaceContext,
) -> HashMap<Entity, PaintContext> {
	let mut contexts = HashMap::<Entity, PaintContext>::default();
	contexts.insert(root, PaintContext::default());
	// pre-order visits a parent before its children, so each node's context is
	// set before we compute and propagate its children's.
	for &entity in ordered {
		let cx = contexts.get(&entity).copied().unwrap_or_default();
		let Ok(node) = query.unresolved_node(entity) else {
			continue;
		};
		// the clip and translation apply in the node's own (already-translated)
		// space, so derive the child context from this node's rect shifted by `cx`.
		let translated_rect = translate_rect(node.layout_rect(), cx.offset);
		let child_clip = if node.is_scroll_container() {
			// clip content to the scrollport so it never paints under the bar
			let scrollport = translate_rect(
				scrollport_rect(&node, query, surface),
				cx.offset,
			);
			Clip(cx.clip.intersect(scrollport))
		} else if node.layout_style().clips() {
			let padding_box =
				BoxModel::from_node(&node, surface).inner_rect(translated_rect);
			Clip(cx.clip.intersect(padding_box))
		} else {
			cx.clip
		};
		// descendants additionally scroll by this node's own offset
		let child_offset = cx.offset - node.scroll_offset();
		let child_cx = PaintContext {
			clip: child_clip,
			offset: child_offset,
		};
		for child in tree.children_of(entity) {
			contexts.insert(child, child_cx);
		}
	}
	contexts
}

/// A paint clip: the rectangular region, in the surface's signed units, that
/// may be painted. `overflow: visible` uses [`Clip::NONE`] (the full viewport), an
/// overflow container narrows it to its padding box. Composes with the buffer's
/// own `[0, size)` bound, so this only carries the overflow clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip(pub IRect);

impl Clip {
	/// An effectively unbounded clip (`overflow: visible`): the buffer's own
	/// `[0, size)` bound still applies at write time.
	pub const NONE: Self = Self(IRect {
		min: IVec2::new(i32::MIN / 2, i32::MIN / 2),
		max: IVec2::new(i32::MAX / 2, i32::MAX / 2),
	});

	/// Intersect this clip with `other`, the operation that nests clips as the
	/// paint walk descends into overflow containers.
	pub fn intersect(self, other: IRect) -> IRect { self.0.intersect(other) }

	/// Map a signed cell position to the unsigned grid, returning `None` when it
	/// falls outside the clip or has a negative component. The `>= size` upper
	/// bound is enforced by [`AsBuffer::set`].
	pub fn cell(self, pos: IVec2) -> Option<UVec2> {
		(pos.x >= self.0.min.x
			&& pos.y >= self.0.min.y
			&& pos.x < self.0.max.x
			&& pos.y < self.0.max.y
			&& pos.x >= 0
			&& pos.y >= 0)
			.then(|| UVec2::new(pos.x as u32, pos.y as u32))
	}
}
