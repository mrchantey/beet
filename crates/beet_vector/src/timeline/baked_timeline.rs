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
	/// The clips and cues the run's calls played and captioned.
	#[cfg(feature = "audio")]
	media: TimelineMedia,
}

impl BakedTimeline {
	/// `timeline`, sampled over `bodies`.
	pub fn new(timeline: Timeline, bodies: TimelineBodies) -> Self {
		Self {
			timeline,
			bodies,
			#[cfg(feature = "audio")]
			media: default(),
		}
	}

	/// This timeline with the clips and cues its calls played and captioned.
	#[cfg(feature = "audio")]
	pub fn with_media(mut self, media: TimelineMedia) -> Self {
		self.media = media;
		self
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
