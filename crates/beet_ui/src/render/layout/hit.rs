//! The geometric hit test every surface shares: a point resolved to the
//! topmost box covering it, through the same paint order, scroll transform
//! and clip the paint applied, and refined to the inline text under it by
//! the spans the layout recorded ([`InlineRects`]).
use super::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;

/// Resolves a point on a surface, in its units, to the entity under it.
#[derive(SystemParam)]
pub struct SurfaceHit<'w, 's> {
	charcell: CharcellQuery<'w, 's>,
	tree: CharcellTree<'w, 's>,
	surfaces: SurfaceContexts<'w, 's>,
	inline: Query<'w, 's, &'static InlineRects>,
}

impl SurfaceHit<'_, '_> {
	/// The deepest box in paint order covering `point` on the surface rooted
	/// at `root`, a full-width block even with nothing painted, `None` off
	/// every box.
	pub fn box_at(&self, root: Entity, point: IVec2) -> Option<Entity> {
		self.resolve(root, point).map(|(entity, _)| entity)
	}

	/// The entity under `point`: the [box](Self::box_at) covering it, or
	/// where that box flows inline text, the text's own entity under the
	/// point, so a press on a link's words lands on the link.
	pub fn entity_at(&self, root: Entity, point: IVec2) -> Option<Entity> {
		let (owner, offset) = self.resolve(root, point)?;
		self.inline
			.get(owner)
			.ok()
			.and_then(|spans| {
				spans.0.iter().find_map(|(entity, rect)| {
					contains(translate_rect(*rect, offset), point)
						.then_some(*entity)
				})
			})
			.or(Some(owner))
	}

	/// The box [`Self::box_at`] finds, beside the scroll translation it
	/// paints at.
	fn resolve(&self, root: Entity, point: IVec2) -> Option<(Entity, IVec2)> {
		let surface = self.surfaces.get(root)?;
		let ordered = self.tree.pre_order(root);
		let contexts = resolve_contexts(
			root,
			&ordered,
			&self.charcell,
			&self.tree,
			surface,
		);
		paint_order(root, &self.charcell, &self.tree)
			.into_iter()
			.rev()
			.find(|&entity| hit(entity, point, &contexts, &self.charcell))
			.map(|entity| {
				let offset = contexts
					.get(&entity)
					.map(|cx| cx.offset)
					.unwrap_or_default();
				(entity, offset)
			})
	}
}

/// Whether `rect`, its max edges exclusive, contains `point`.
fn contains(rect: IRect, point: IVec2) -> bool {
	point.x >= rect.min.x
		&& point.x < rect.max.x
		&& point.y >= rect.min.y
		&& point.y < rect.max.y
}

/// Whether `entity`'s scroll-transformed, clipped rect contains `point`.
fn hit(
	entity: Entity,
	point: IVec2,
	contexts: &HashMap<Entity, PaintContext>,
	query: &CharcellQuery,
) -> bool {
	let Ok(node) = query.unresolved_node(entity) else {
		return false;
	};
	// display:none nodes have no painted rect; a zero-area rect can't be hit.
	let rect = node.layout_rect();
	if rect.is_empty() {
		return false;
	}
	let cx = contexts.get(&entity).copied().unwrap_or(PaintContext {
		clip: Clip::NONE,
		offset: IVec2::ZERO,
	});
	// the clip keeps a scrolled-away point unhittable, exactly as it is
	// unpainted.
	cx.clip.cell(point).is_some()
		&& contains(translate_rect(rect, cx.offset), point)
}
