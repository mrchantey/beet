//! [`TimelinePicture`], one picture of a world shown at instants of its
//! timeline.
use crate::prelude::*;
use alloc::sync::Arc;
use core::time::Duration;

/// One picture of a world, an outermost `<svg>` such as a [`ShapeView`],
/// shown at any instant of the timeline the document it is in was baked
/// into, in a scheme: what a timeline frame draws and an animated svg
/// writes. With no timeline every instant is the picture as it is.
#[derive(Clone)]
pub(crate) struct TimelinePicture {
	/// The outermost `<svg>`.
	view: Entity,
	/// The timeline and where its document was built.
	baked: Option<BakedSite>,
	/// The scheme it is shown in, the tree's own where `None`, else light.
	scheme: Option<ColorScheme>,
}

/// A timeline, its sampler and the site the document its addresses are in
/// was activated at.
#[derive(Clone)]
pub(crate) struct BakedSite {
	/// What the run did.
	pub timeline: Arc<Timeline>,
	/// Its values at any instant.
	pub sampler: Arc<TimelineSampler>,
	/// The entity the document was activated at.
	pub site: Entity,
}

impl TimelinePicture {
	/// The `<svg>` `view`, as it is.
	pub fn new(view: Entity) -> Self {
		Self {
			view,
			baked: None,
			scheme: None,
		}
	}

	/// The first `<svg>` beneath `root`, breadth first, so a picture nested
	/// in another is shown whole, stepping into the content a layout
	/// transcludes ([`RenderTreeQuery`]), at the timeline the site above it
	/// was baked into where one was ([`BakedTimeline`]). `None` where the tree
	/// holds no `<svg>`.
	///
	/// # Errors
	/// Errors where its timeline cannot be sampled.
	pub fn in_tree(world: &mut World, root: Entity) -> Result<Option<Self>> {
		let found = world.with_state::<(
			ElementQuery,
			RenderTreeQuery,
			AncestorQuery<(Entity, &BakedTimeline)>,
		), _>(|(elements, tree, baked)| {
			let view =
				tree.iter_descendants_inclusive(root).find(|entity| {
					elements
						.get(*entity)
						.is_ok_and(|element| element.tag() == "svg")
				})?;
			let baked = baked
				.get(view)
				.ok()
				.map(|(site, baked)| (site, baked.clone()));
			(view, baked).xsome()
		});
		let Some((view, baked)) = found else {
			return Ok(None);
		};
		let picture = Self::new(view);
		match baked {
			Some((site, baked)) => {
				picture.with_timeline(world, &baked, site)?
			}
			None => picture,
		}
		.xsome()
		.xok()
	}

	/// This picture at instants of `baked`, the timeline the document built
	/// at `site` was baked into.
	///
	/// # Errors
	/// Errors where the timeline cannot be sampled
	/// ([`TimelineSampler::new`]).
	pub fn with_timeline(
		mut self,
		world: &World,
		baked: &BakedTimeline,
		site: Entity,
	) -> Result<Self> {
		self.baked = Some(BakedSite {
			timeline: Arc::new(baked.timeline().clone()),
			sampler: Arc::new(baked.sampler(world)?),
			site,
		});
		self.xok()
	}

	/// This picture in `scheme`.
	pub fn with_scheme(mut self, scheme: ColorScheme) -> Self {
		self.scheme = Some(scheme);
		self
	}

	/// The `<svg>` shown.
	pub fn view(&self) -> Entity { self.view }

	/// The timeline shown, `None` for the picture as it is.
	pub fn baked(&self) -> Option<&BakedSite> { self.baked.as_ref() }

	/// How long the timeline runs, zero with none.
	pub fn duration(&self) -> Duration {
		self.baked
			.as_ref()
			.map_or(Duration::ZERO, |baked| baked.timeline.duration())
	}

	/// The scheme it is shown in, light where the tree pins none.
	pub fn scheme(&self) -> ColorScheme {
		self.scheme.unwrap_or(ColorScheme::Light)
	}

	/// Shows the picture at `time` in `world`: the timeline's values then
	/// written into the scene, the scheme pinned, and the shapes, their
	/// looks and the cascade synced as a tree finishing is.
	///
	/// # Errors
	/// Errors where the timeline cannot be written at `time`.
	pub fn show(&self, world: &mut World, time: Duration) -> Result {
		if let Some(baked) = &self.baked {
			baked.sampler.apply(world, baked.site, time)?;
		}
		self.sync(world);
		Ok(())
	}

	/// Pins the scheme and syncs the tree, after a change written outside a
	/// timeline's show. Where it is shown in no scheme and its tree wears
	/// none, it is pinned light, as [`Self::scheme`] reads it, so a token
	/// declared per scheme alone resolves.
	pub fn sync(&self, world: &mut World) {
		let scheme = self.scheme.or_else(|| {
			world
				.with_state::<AncestorQuery<&ColorScheme>, _>(|schemes| {
					schemes.get(self.view).is_err()
				})
				.then_some(ColorScheme::Light)
		});
		if let Some(scheme) = scheme
			&& world.get::<ColorScheme>(self.view) != Some(&scheme)
		{
			world.entity_mut(self.view).insert(scheme);
		}
		world.run_schedule(PostParseTree);
	}
}
