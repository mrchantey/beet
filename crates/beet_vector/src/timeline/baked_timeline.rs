//! [`BakedTimeline`], the timeline the document at a site was baked into,
//! and the scenes it is sampled over.
use crate::prelude::*;
use beet_scene::prelude::*;

/// The timeline the document activated at this site was baked into, its
/// targets in that document, and the scene bodies it is sampled over: what a
/// frame of any picture beneath the site samples, ie a png render's
/// `--time`.
#[derive(Debug, Clone, Component, Get)]
pub struct BakedTimeline {
	/// What the run did.
	timeline: Timeline,
	/// The document's scene, and every scene an instance within it shows.
	bodies: TimelineBodies,
}

impl BakedTimeline {
	/// `timeline`, sampled over `bodies`.
	pub fn new(timeline: Timeline, bodies: TimelineBodies) -> Self {
		Self { timeline, bodies }
	}

	/// The sampler of this timeline over its bodies, its values read as
	/// `world`'s types.
	///
	/// # Errors
	/// Errors as [`TimelineSampler::new`] does.
	pub fn sampler(&self, world: &World) -> Result<TimelineSampler> {
		TimelineSampler::new(
			&self.timeline,
			&self.bodies,
			&SampleTypes::of(world),
		)
	}
}
