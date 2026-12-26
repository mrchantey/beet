//! The geometric hit test every surface shares: a point resolved to the
//! topmost box covering it, through the same paint order, scroll transform
//! and clip the paint applied, and refined to the inline text under it by
//! the spans the layout recorded ([`InlineRects`]).
use super::*;
use crate::prelude::CellDrawing;
use crate::view::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::Vec2;

/// Resolves a point on a surface, in its units, to the entity under it.
#[derive(SystemParam)]
pub struct SurfaceHit<'w, 's> {
	charcell: CharcellQuery<'w, 's>,
	tree: CharcellTree<'w, 's>,
	surfaces: SurfaceContexts<'w, 's>,
	inline: Query<'w, 's, &'static InlineRects>,
	drawings: Query<'w, 's, &'static CellDrawing>,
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
	/// point, so a press on a link's words lands on the link, and where it is
	/// a picture drawn in cells, the part drawn there.
	pub fn entity_at(&self, root: Entity, point: IVec2) -> Option<Entity> {
		let (owner, offset) = self.resolve(root, point)?;
		if let Some(part) = self.part_at(root, owner, point - offset) {
			return Some(part);
		}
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

	/// Where `point` on the surface rooted at `root` falls on the subject
	/// `view` shows, `None` where it shows none or is not laid out. A point
	/// off the view still falls somewhere past the subject's edge, for a drag
	/// that left it.
	pub fn subject_point(
		&self,
		root: Entity,
		view: Entity,
		point: IVec2,
	) -> Option<SubjectPoint> {
		let (surface, contexts) = self.contexts(root)?;
		let node = self.charcell.unresolved_node(view).ok()?;
		let content = node.view_content()?;
		let cx = contexts.get(&view).copied()?;
		let place = ContentPlace::new(&node, &self.charcell, surface, cx);
		let unit = ContentUnit::new(content, &node, surface);
		let extent = unit.to_surface(content.size());
		let shown = contains(content_rect_at(place.origin, extent), point)
			&& place.clip.cell(point).is_some()
			&& self.topmost(root, point, &contexts) == Some(view);
		let position = unit.point(point - place.origin);
		Some(SubjectPoint {
			// a terminal's last cell may be only part filled
			position: match shown {
				true => position.min(content.size().as_vec2() - Vec2::ONE),
				false => position,
			},
			shown,
		})
	}

	/// The part of the [`CellDrawing`] `owner` is drawn at `point`, where it
	/// is one.
	fn part_at(
		&self,
		root: Entity,
		owner: Entity,
		point: IVec2,
	) -> Option<Entity> {
		let drawing = self.drawings.get(owner).ok()?;
		let node = self.charcell.unresolved_node(owner).ok()?;
		let content = BoxModel::from_node(&node, self.surfaces.get(root)?)
			.content_rect(node.layout_rect());
		drawing.entity_at(point - content.min)
	}

	/// The box [`Self::box_at`] finds, beside the scroll translation it
	/// paints at.
	fn resolve(&self, root: Entity, point: IVec2) -> Option<(Entity, IVec2)> {
		let (_, contexts) = self.contexts(root)?;
		let entity = self.topmost(root, point, &contexts)?;
		let offset = contexts
			.get(&entity)
			.map(|cx| cx.offset)
			.unwrap_or_default();
		Some((entity, offset))
	}

	/// The surface rooted at `root` and the scroll and clip each box of it
	/// paints under.
	fn contexts(
		&self,
		root: Entity,
	) -> Option<(SurfaceContext, HashMap<Entity, PaintContext>)> {
		let surface = self.surfaces.get(root)?;
		let ordered = self.tree.pre_order(root);
		let contexts = resolve_contexts(
			root,
			&ordered,
			&self.charcell,
			&self.tree,
			surface,
		);
		Some((surface, contexts))
	}

	/// The last painted box covering `point`.
	fn topmost(
		&self,
		root: Entity,
		point: IVec2,
		contexts: &HashMap<Entity, PaintContext>,
	) -> Option<Entity> {
		paint_order(root, &self.charcell, &self.tree)
			.into_iter()
			.rev()
			.find(|&entity| hit(entity, point, contexts, &self.charcell))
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
