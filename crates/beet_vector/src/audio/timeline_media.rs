//! [`TimelineMedia`], the clips and cues a bake's calls played and
//! captioned.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_av::prelude::*;

/// What each call of a baked timeline played and captioned, by the place of
/// the action called in the document, as its [`TimelineEdit::Call`] keys it:
/// each [`PlayAudio`]'s clip and each [`Cues`]' cues as the run found them,
/// read from their files as the document built. A timeline's scene holds
/// only where each file is, so this is what lets a baked timeline be mixed
/// down and captioned with no world and no store ([`AudioMixer::of_timeline`],
/// [`Cues::of_timeline`]).
#[derive(Debug, Default, Clone, PartialEq, Get)]
pub struct TimelineMedia {
	/// The clip each [`PlayAudio`] called played, by its place.
	clips: HashMap<SceneAddress, Arc<AudioFrame>>,
	/// The cues beside each action called, by its place.
	cues: HashMap<SceneAddress, Vec<Cue>>,
}

impl TimelineMedia {
	/// Records `clip` as what the [`PlayAudio`] `action` plays, where the
	/// player beside the clock at `clock` records, or the failure keying it.
	pub(crate) fn record_clip(
		world: &mut World,
		clock: Entity,
		action: Entity,
		clip: Arc<AudioFrame>,
	) {
		Self::record(world, clock, action, |media, place| {
			media.clips.insert(place, clip);
		});
	}

	/// Records `cues` as those beside the action `action`, where the player
	/// beside the clock at `clock` records, or the failure keying it.
	pub(crate) fn record_cues(
		world: &mut World,
		clock: Entity,
		action: Entity,
		cues: Vec<Cue>,
	) {
		Self::record(world, clock, action, |media, place| {
			media.cues.insert(place, cues);
		});
	}

	/// Keys `action` by its place and hands it to `func` with the recording's
	/// media, where the player beside `clock` records.
	fn record(
		world: &mut World,
		clock: Entity,
		action: Entity,
		func: impl FnOnce(&mut Self, SceneAddress),
	) {
		if !TimelinePlayer::records(world, clock) {
			return;
		}
		let place = TimelinePlayer::place(world, clock, action, action);
		if let Some(recording) = world
			.get_mut::<TimelinePlayer>(clock)
			.and_then(|player| player.into_inner().recording_mut())
		{
			match place {
				Ok(place) => func(recording.media_mut(), place),
				Err(failure) => recording.push_failure(failure),
			}
		}
	}
}
