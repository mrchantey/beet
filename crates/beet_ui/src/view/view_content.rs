//! How a subject's content fits its view's box: its unit on each surface, the
//! size the box offers it, and where a point on the surface falls in it.
use crate::prelude::*;
use crate::render::*;
use beet_core::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::UVec2;
use bevy::math::Vec2;

/// What a subject gives its views, cells before pixels where it holds both.
#[derive(QueryData)]
pub(crate) struct SubjectContent {
	grid: Option<&'static CellGrid>,
	frame: Option<&'static PixelFrame>,
}

/// The content a view shows.
#[derive(Clone, Copy)]
pub(crate) enum ViewContent<'a> {
	/// Rows of character cells.
	Cells(&'a CellGrid),
	/// A frame of pixels.
	Pixels(&'a PixelFrame),
}

impl<'a> ViewContent<'a> {
	/// The content `subject` holds, `None` before it gives any.
	pub fn of(subject: SubjectContentItem<'a, '_>) -> Option<Self> {
		subject
			.grid
			.map(Self::Cells)
			.or_else(|| subject.frame.map(Self::Pixels))
	}

	/// Its size in its own units, cells or pixels.
	pub fn size(&self) -> UVec2 {
		match self {
			Self::Cells(grid) => grid.size(),
			Self::Pixels(frame) => frame.size(),
		}
	}
}

/// How many units of a surface show how many of a subject's: one for one
/// where the two are alike, a cell in the face's pixels, or a pixel as a part
/// of a terminal's nominal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentUnit {
	surface: UVec2,
	subject: UVec2,
}

impl ContentUnit {
	/// The unit of `content` in the view `node` on `surface`, whose cells set
	/// in the view's own font size.
	pub fn new(
		content: ViewContent,
		node: &CharcellNodeData,
		surface: SurfaceContext,
	) -> Self {
		let on_terminal = surface.text == TextMeasure::Cells;
		let (surface, subject) = match content {
			ViewContent::Cells(_) => (
				TextSetting::of(node.visual_style(), surface)
					.extent(UVec2::ONE),
				UVec2::ONE,
			),
			ViewContent::Pixels(_) if on_terminal => {
				(UVec2::ONE, KittyImage::CELL_PX)
			}
			ViewContent::Pixels(_) => (UVec2::ONE, UVec2::ONE),
		};
		Self { surface, subject }
	}

	/// The units of the surface `size` of the subject takes.
	pub fn to_surface(&self, size: UVec2) -> UVec2 {
		let scaled = size * self.surface;
		UVec2::new(
			scaled.x.div_ceil(self.subject.x),
			scaled.y.div_ceil(self.subject.y),
		)
	}

	/// How much of the subject fits whole in `size` of the surface.
	pub fn to_subject(&self, size: UVec2) -> UVec2 {
		size * self.subject / self.surface
	}

	/// The place on the subject of the unit of the surface at `position`,
	/// both from the content's top left: the subject's unit it falls in,
	/// or the pixel in its middle where it covers several.
	pub fn point(&self, position: IVec2) -> Vec2 {
		let middle = (position * 2 + IVec2::ONE) * self.subject.as_ivec2();
		middle.div_euclid(self.surface.as_ivec2() * 2).as_vec2()
	}
}

/// Where a view paints its subject's content.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ContentPlace {
	/// The content's top left, moved by the view's own scroll.
	pub origin: IVec2,
	/// What of the content shows: a scrolled view's scrollport, any other's
	/// content box, within what its ancestors clip it to.
	pub clip: Clip,
}

impl ContentPlace {
	/// Where the view `node` paints its content in `cx`.
	pub fn new(
		node: &CharcellNodeData,
		query: &CharcellQuery,
		surface: SurfaceContext,
		cx: PaintContext,
	) -> Self {
		let flow = flow_rect(node, query, surface);
		let shown = match node.is_scroll_container() {
			true => scrollport_rect(node, query, surface),
			false => flow,
		};
		Self {
			origin: flow.min + cx.offset - node.scroll_offset(),
			clip: Clip(cx.clip.intersect(translate_rect(shown, cx.offset))),
		}
	}
}

/// Where a point on a surface falls on the subject of a view, as
/// [`SurfaceHit::subject_point`] answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubjectPoint {
	/// The place from the subject's top left, in its cells or its pixels.
	pub position: Vec2,
	/// Whether the view shows its subject there: `false` past the subject's
	/// edge, on the view's border and everywhere off it, as a drag that began
	/// on it ends.
	pub shown: bool,
}

/// ECS system: offer each subject the size the box of the view holding its
/// lease has room for, where it holds content to be sized by.
pub(super) fn offer_sizes(
	holders: Populated<(Entity, &LeaseHolderOf)>,
	mut offered: Query<Option<&mut OfferedSize>>,
	charcell: CharcellQuery,
	surfaces: SurfaceContexts,
	surface_of: SurfaceQuery,
	mut commands: Commands,
) {
	for (view, lease) in holders.iter() {
		let Some(surface) = surface_of
			.surface_of(view)
			.and_then(|root| surfaces.get(root))
		else {
			continue;
		};
		let Ok(node) = charcell.unresolved_node(view) else {
			continue;
		};
		let Some(content) = node.view_content() else {
			continue;
		};
		let flow = flow_rect(&node, &charcell, surface);
		let size = ContentUnit::new(content, &node, surface)
			.to_subject(flow.size().max(IVec2::ZERO).as_uvec2());
		// a view with no room, ie one hidden, leaves its subject as it was
		if size.cmpeq(UVec2::ZERO).any() {
			continue;
		}
		match offered.get_mut(lease.subject()) {
			Ok(Some(mut held)) => {
				held.set_if_neq(OfferedSize(size));
			}
			_ => {
				commands
					.entity(lease.subject())
					.try_insert(OfferedSize(size));
			}
		}
	}
}

/// The box `size` takes from the `origin` of a [`ContentPlace`].
pub(crate) fn content_rect_at(origin: IVec2, size: UVec2) -> IRect {
	IRect::from_corners(origin, origin + size.as_ivec2())
}

#[cfg(test)]
mod test {
	use super::*;

	/// A cell on a panel is the face's pixels, and a pixel on a terminal the
	/// middle of the cell it falls in.
	#[beet_core::test]
	fn converts_between_units() {
		let panel = ContentUnit {
			surface: UVec2::new(10, 20),
			subject: UVec2::ONE,
		};
		panel
			.to_surface(UVec2::new(4, 2))
			.xpect_eq(UVec2::new(40, 40));
		panel
			.to_subject(UVec2::new(49, 41))
			.xpect_eq(UVec2::new(4, 2));
		panel.point(IVec2::new(19, 20)).xpect_eq(Vec2::new(1., 1.));
		panel.point(IVec2::new(-1, 0)).xpect_eq(Vec2::new(-1., 0.));

		let terminal = ContentUnit {
			surface: UVec2::ONE,
			subject: UVec2::new(10, 20),
		};
		terminal
			.to_surface(UVec2::new(41, 40))
			.xpect_eq(UVec2::new(5, 2));
		terminal
			.to_subject(UVec2::new(5, 2))
			.xpect_eq(UVec2::new(50, 40));
		terminal
			.point(IVec2::new(1, 0))
			.xpect_eq(Vec2::new(15., 10.));
	}
}
