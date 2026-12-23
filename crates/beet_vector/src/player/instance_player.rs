//! [`InstancePlayer`], the instance it holds played where it stands.
use crate::prelude::*;
use beet_ui::prelude::*;

/// Plays the document instance it holds, its picture and sound together,
/// with a play button and a seek slider, following the instance as its props
/// change: what an editor shows beside the controls editing them.
///
/// ```html
/// <SeedFile path="design/logo/default.json">
/// 	<div {ScriptRecord{src:"scripts/logo.js", call:"BeetLogo.parts", input:$record}}>
/// 		<InstancePlayer speaker="default">
/// 			<Instance document="design/LogoSplash.bsx" props=$record/>
/// 		</InstancePlayer>
/// 	</div>
/// </SeedFile>
/// ```
///
/// The first instance beneath it plays, on a live surface alone
/// ([`BakedPlayer`]): held [`Inert`], so its load verbs run only as it is
/// baked, and anywhere else the picture stands as it is authored. A page
/// with no runtime plays a document's derived files instead
/// ([`StaticPlayer`]).
///
/// A prop bound by the picture moves it at once, whatever time it shows, and
/// the timeline is baked again from the new props once an edit pauses, the
/// player keeping its time and playing on. A value is bound or animated,
/// never both, so a tween reads a prop as its `to`.
#[template]
pub fn InstancePlayer(
	/// What it shows before it is played or sought, its end by default.
	poster: Option<PlayerPoster>,
	/// The device it plays its sound on, by name, ie `default`, opened only
	/// on a live surface. With none named it plays on a
	/// [`Speaker`](beet_av::prelude::Speaker) declared above it, else silent.
	speaker: Option<SmolStr>,
) -> impl Bundle {
	rsx! {
		<figure {(
			PlayerInstance,
			Inert,
			poster.unwrap_or_default(),
			OnSpawn::insert_option(speaker.map(PlayerSpeaker)),
		)}>
			<slot/>
			{player_controls()}
		</figure>
	}
}

/// Marks an [`InstancePlayer`]'s `<figure>`, whose first instance a runtime
/// plays ([`BakedPlayer`]).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PlayerInstance;

/// The captions, play button and seek slider of a player, which a
/// [`BakedPlayer`] and a [`StaticPlayer`]'s script answer alike.
pub(super) fn player_controls() -> impl Bundle {
	rsx! {
		<figcaption aria-live="polite"/>
		<div>
			<button
				type="button"
				aria-label="Play"
				{Classes::new([classes::BTN, classes::BTN_TONAL])}
				{PlayerToggle}
			>"Play"</button>
			<input
				type="range"
				aria-label="Seek"
				min="0"
				max="0"
				step="0.01"
				{Value::Float(0.)}
				{Classes::new([classes::SLIDER])}
				{SliderInput}
				{PlayerSeek}
			/>
		</div>
	}
}
