//! Prepare phase: ensure all nodes in a buffer tree have the required layout
//! components before measure and layout systems run.
use super::*;
// explicit import shadows the bevy_ui `ScrollPosition` that leaks through
// `beet_core::prelude` when `bevy_default` is co-enabled.
use crate::input::ScrollPosition;
use crate::style::LayoutStyle;
use beet_core::prelude::*;

/// Insert [`IntrinsicSize`], [`LayoutRect`], and (on scroll containers)
/// [`ScrollPosition`] on every node in a buffer tree (rooted at a `B` component)
/// that is missing them.
///
/// Walks the tree via [`CharcellTree`], resolving [`Portal`] holders so
/// transcluded content is prepared too. Structural mutations are isolated to
/// this step so the measure, layout, and paint phases can run pure query access
/// without command buffering.
///
/// A [`Comment`]/[`Doctype`] node is non-visual (the terminal twin of the HTML
/// renderer skipping comments): it gets no layout box, so it reserves no row and
/// `CharcellQuery` drops it for lacking an [`IntrinsicSize`].
pub(crate) fn prepare_charcell_tree(
	mut commands: Commands,
	roots: Populated<Entity, With<SurfaceMetrics>>,
	tree: CharcellTree,
	has_intrinsic: Query<(), With<IntrinsicSize>>,
	has_layout: Query<(), With<LayoutRect>>,
	has_inline: Query<(), With<InlineRects>>,
	// a node becomes a scroll container when its resolved layout style scrolls an
	// axis; it then carries a persistent ScrollPosition.
	layout: Query<&LayoutStyle>,
	has_scroll: Query<(), With<ScrollPosition>>,
	non_visual: Query<(), Punctuation>,
) {
	for root in roots.iter() {
		for entity in tree.pre_order(root) {
			// a comment/doctype is non-visual: leave it without a layout box.
			if non_visual.contains(entity) {
				continue;
			}
			if !has_intrinsic.contains(entity) {
				commands.entity(entity).insert(IntrinsicSize::default());
			}
			if !has_layout.contains(entity) {
				commands.entity(entity).insert(LayoutRect::default());
			}
			if !has_inline.contains(entity) {
				commands.entity(entity).insert(InlineRects::default());
			}
			let scrolls = layout.get(entity).is_ok_and(|style| {
				style.overflow_x.is_scroll() || style.overflow_y.is_scroll()
			});
			if scrolls && !has_scroll.contains(entity) {
				commands.entity(entity).insert(ScrollPosition::default());
			}
		}
	}
}
