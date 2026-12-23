//! [`ReadMedia`], the sounds and words a document already read, given to
//! another build of it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_av::prelude::*;

/// What the document at a site read of its package, each by its `src`: on
/// the root of another build of it, every [`PlayAudio`] and [`Cues`] beneath
/// takes its file from here rather than reading it again.
#[derive(Debug, Default, Clone, Component)]
pub struct ReadMedia {
	/// The clip of each `PlayAudio.src`.
	clips: HashMap<FwdPath, Arc<AudioFrame>>,
	/// The cues of each `Cues.src`.
	cues: HashMap<FwdPath, Vec<Cue>>,
}

impl ReadMedia {
	/// What everything at or below `site` read, once it has settled.
	pub fn of_site(world: &mut World, site: Entity) -> Self {
		world.with_state::<(
			Query<&Children>,
			Query<(&PlayAudio, &PlayAudioClip)>,
			Query<&Cues>,
		), _>(|(children, clips, cues)| {
			let mut media = Self::default();
			for entity in children.iter_descendants_inclusive(site) {
				if let Ok((play, clip)) = clips.get(entity) {
					media.clips.insert(play.src.clone(), clip.0.clone());
				}
				if let Ok(cues) = cues.get(entity)
					&& let Some(src) = &cues.src
				{
					media.cues.insert(src.clone(), cues.cues.clone());
				}
			}
			media
		})
	}

	/// The clip of `src` held at or above `entity`.
	pub(super) async fn clip(
		entity: &AsyncEntity,
		src: &FwdPath,
	) -> Result<Option<Arc<AudioFrame>>> {
		let src = src.clone();
		Self::find(entity, move |media| media.clips.get(&src).cloned()).await
	}

	/// The cues of `src` held at or above `entity`.
	pub(super) async fn cues(
		entity: &AsyncEntity,
		src: &FwdPath,
	) -> Result<Option<Vec<Cue>>> {
		let src = src.clone();
		Self::find(entity, move |media| media.cues.get(&src).cloned()).await
	}

	/// What `func` answers of the nearest held at or above `entity`.
	async fn find<T: 'static + Send + Sync>(
		entity: &AsyncEntity,
		func: impl 'static + Send + FnOnce(&Self) -> Option<T>,
	) -> Result<Option<T>> {
		entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, held| {
				held.get(entity).ok().and_then(func)
			})
			.await
	}
}
