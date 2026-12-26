use super::*;
use crate::prelude::BitmapFace;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::IVec2;
use zeno::Command;
use zeno::Fill;
use zeno::Transform;

/// Every primitive a frame paints, grouped by the entity painting it in
/// paint order, compared with the last frame's to find what changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DisplayList {
	items: Vec<(Entity, Vec<Paint>)>,
}

/// One primitive clipped to the region its box may paint, with the pixels
/// it can touch.
#[derive(Debug, Clone, PartialEq)]
pub struct Paint {
	pub primitive: Primitive,
	/// The region the primitive is clipped to, the surface where unclipped.
	pub clip: IRect,
	/// The pixels the primitive can touch, within its clip.
	pub bounds: IRect,
}

/// A shape a box paints.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
	/// A rectangle filled, its corners rounded by `radii` clockwise from the
	/// top left.
	Rect {
		rect: IRect,
		radii: [f32; 4],
		color: Rgba8,
	},
	/// The band between `outer` and `inner`, each rounded by its radii, a
	/// border drawn whole.
	Ring {
		outer: IRect,
		outer_radii: [f32; 4],
		inner: IRect,
		inner_radii: [f32; 4],
		color: Rgba8,
	},
	/// A line of text in a bitmap face at a whole `multiple` of its size,
	/// `origin` its top left.
	Glyphs {
		origin: IVec2,
		text: String,
		face: BitmapFace,
		multiple: u32,
		color: Rgba8,
	},
	/// A path in its own units, placed on the surface by `transform`.
	Path {
		commands: Vec<Command>,
		transform: [f32; 6],
		style: PathStyle,
		color: Rgba8,
	},
}

/// How a [`Primitive::Path`] covers its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathStyle {
	/// Its inside filled by a rule.
	Fill(Fill),
	/// Its outline stroked this wide, in its own units.
	Stroke(f32),
}

impl DisplayList {
	/// Paints `paints` as `entity`'s, after every entity added before it.
	pub fn push(&mut self, entity: Entity, paints: Vec<Paint>) {
		if !paints.is_empty() {
			self.items.push((entity, paints));
		}
	}

	/// Each entity with what it paints, in paint order.
	pub fn items(&self) -> &[(Entity, Vec<Paint>)] { &self.items }

	/// Every paint in paint order.
	pub fn paints(&self) -> impl Iterator<Item = &Paint> {
		self.items.iter().flat_map(|(_, paints)| paints)
	}

	/// The regions within `surface` that differ between this list and
	/// `previous`: where an entity painted something else, the bounds of what
	/// it painted and paints. A change in paint order, which may restack any
	/// overlap, damages the whole surface.
	pub fn damage(&self, previous: &DisplayList, surface: IRect) -> Vec<IRect> {
		let order = |list: &DisplayList| {
			list.items
				.iter()
				.map(|(entity, _)| *entity)
				.collect::<Vec<_>>()
		};
		let (now, before) = (order(self), order(previous));
		let kept = now.iter().filter(|entity| before.contains(entity));
		let kept_before = before.iter().filter(|entity| now.contains(entity));
		if !kept.eq(kept_before) {
			return vec![surface];
		}
		let paints_of = |list: &DisplayList, entity: Entity| {
			list.items
				.iter()
				.find(|(other, _)| *other == entity)
				.map(|(_, paints)| paints.clone())
				.unwrap_or_default()
		};
		let mut damage = Vec::<IRect>::new();
		for entity in now.iter().chain(before.iter()) {
			let (paints, painted) =
				(paints_of(self, *entity), paints_of(previous, *entity));
			if paints == painted {
				continue;
			}
			for paint in paints.iter().chain(painted.iter()) {
				let rect = paint.bounds.intersect(surface);
				if !rect.is_empty() {
					merge_damage(&mut damage, rect);
				}
			}
		}
		damage
	}
}

/// Add `rect` to `damage`, merging it with every rectangle it overlaps so no
/// pixel repaints twice.
fn merge_damage(damage: &mut Vec<IRect>, mut rect: IRect) {
	while let Some(index) = damage
		.iter()
		.position(|other| !other.intersect(rect).is_empty())
	{
		rect = rect.union(damage.swap_remove(index));
	}
	damage.push(rect);
}

impl Paint {
	/// `primitive` clipped to `clip`, its bounds measured.
	pub fn new(primitive: Primitive, clip: IRect) -> Self {
		let bounds = primitive.bounds().intersect(clip);
		Self {
			primitive,
			clip,
			bounds,
		}
	}
}

impl Primitive {
	/// The pixels this primitive can touch.
	pub fn bounds(&self) -> IRect {
		match self {
			Self::Rect { rect, .. } => *rect,
			Self::Ring { outer, .. } => *outer,
			Self::Glyphs {
				origin,
				text,
				face,
				multiple,
				..
			} => {
				let cell = face.glyph_size() * *multiple;
				let columns = text.chars().count() as i32;
				IRect::from_corners(
					*origin,
					*origin
						+ IVec2::new(columns * cell.x as i32, cell.y as i32),
				)
			}
			Self::Path {
				commands,
				transform,
				style,
				..
			} => {
				let bounds = match style {
					PathStyle::Fill(fill) => zeno::bounds(
						commands,
						*fill,
						Some(to_transform(transform)),
					),
					PathStyle::Stroke(width) => zeno::bounds(
						commands,
						zeno::Stroke::new(*width),
						Some(to_transform(transform)),
					),
				};
				// a pixel of margin for the coverage of a partial edge
				IRect::new(
					ops::floor(bounds.min.x) as i32 - 1,
					ops::floor(bounds.min.y) as i32 - 1,
					ops::ceil(bounds.max.x) as i32 + 1,
					ops::ceil(bounds.max.y) as i32 + 1,
				)
			}
		}
	}
}

/// A zeno [`Transform`] from its six numbers, svg's `matrix(a b c d e f)`.
pub(crate) fn to_transform([a, b, c, d, e, f]: &[f32; 6]) -> Transform {
	Transform::new(*a, *b, *c, *d, *e, *f)
}

/// The six numbers of a zeno [`Transform`], svg's `matrix(a b c d e f)`.
pub(crate) fn from_transform(transform: &Transform) -> [f32; 6] {
	[
		transform.xx,
		transform.xy,
		transform.yx,
		transform.yy,
		transform.x,
		transform.y,
	]
}
