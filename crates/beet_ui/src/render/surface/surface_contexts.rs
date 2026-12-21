use super::*;
use beet_core::prelude::*;

/// Every surface root and the [`SurfaceContext`] its tree is laid out in.
#[derive(SystemParam)]
pub struct SurfaceContexts<'w, 's> {
	surfaces: Query<
		'w,
		's,
		(
			Entity,
			&'static SurfaceSize,
			&'static SurfaceMetrics,
			&'static TextMeasure,
		),
	>,
}

impl SurfaceContexts<'_, '_> {
	/// The context of the surface rooted at `root`, `None` for an entity that
	/// roots none.
	pub fn get(&self, root: Entity) -> Option<SurfaceContext> {
		self.surfaces
			.get(root)
			.ok()
			.map(|(_, size, metrics, text)| {
				SurfaceContext::new(size, metrics, text)
			})
	}

	/// Each surface root with its context.
	pub fn iter(&self) -> impl Iterator<Item = (Entity, SurfaceContext)> + '_ {
		self.surfaces.iter().map(|(root, size, metrics, text)| {
			(root, SurfaceContext::new(size, metrics, text))
		})
	}

	/// Whether no surface exists, so nothing lays out or paints.
	pub fn is_empty(&self) -> bool { self.surfaces.is_empty() }
}

impl SurfaceContext {
	/// The context a root's surface components describe.
	pub fn new(
		size: &SurfaceSize,
		metrics: &SurfaceMetrics,
		text: &TextMeasure,
	) -> Self {
		Self {
			size: size.0,
			metrics: *metrics,
			text: *text,
		}
	}
}
