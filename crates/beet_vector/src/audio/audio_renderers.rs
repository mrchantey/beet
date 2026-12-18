//! [`WavRenderer`] and [`WebVttRenderer`], a tree's baked timeline answered as
//! its sound and its words.
use crate::prelude::*;
use beet_av::prelude::*;
use beet_net::prelude::*;

/// Answers `audio/wav`, the mix down of the timeline a tree was baked into
/// ([`AudioMixer::of_timeline`]): every [`PlayAudio`] call gained as it was
/// heard, lasting as long as the timeline. So `beet render --accept=audio/wav`
/// writes a document's sound. A tree baked into no timeline is refused with
/// `406`.
#[derive(Debug, Default, Clone)]
pub struct WavRenderer;

impl DocRenderer for WavRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Wav] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		let baked = baked_in_tree(cx.world, cx.entity, MediaType::Wav)?;
		let mix = AudioMixer::of_timeline(&baked, &SampleTypes::of(cx.world))?
			.mix_down();
		AudioClip::Pcm(mix).into_wav()?.xok()
	}
}

impl Installer for WavRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

/// Answers `text/vtt`, the cues of the timeline a tree was baked into, each
/// timed from the call it captions ([`Cues::of_timeline`]). So
/// `beet render --accept=text/vtt` writes a document's subtitles. A tree
/// baked into no timeline is refused with `406`.
#[derive(Debug, Default, Clone)]
pub struct WebVttRenderer;

impl DocRenderer for WebVttRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Vtt] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		let baked = baked_in_tree(cx.world, cx.entity, MediaType::Vtt)?;
		MediaBytes::new_string(
			MediaType::Vtt,
			Cues::of_timeline(&baked).to_webvtt(),
		)
		.xok()
	}
}

impl Installer for WebVttRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

/// The timeline `root` was baked into, held at or above it, else at the
/// first site under it, refused with `406` where there is none.
fn baked_in_tree(
	world: &mut World,
	root: Entity,
	media_type: MediaType,
) -> Result<BakedTimeline, RenderError> {
	world
		.with_state::<(
			AncestorQuery<&BakedTimeline>,
			RenderTreeQuery,
			Query<&BakedTimeline>,
		), _>(|(above, tree, baked)| {
			above.get(root).ok().cloned().or_else(|| {
				tree.iter_descendants_inclusive(root)
					.find_map(|entity| baked.get(entity).ok().cloned())
			})
		})
		.ok_or_else(|| {
			BevyError::from(HttpError::new(
				StatusCode::NOT_ACCEPTABLE,
				format!(
					"the page was baked into no timeline to answer as `{media_type}`"
				),
			))
			.into()
		})
}
