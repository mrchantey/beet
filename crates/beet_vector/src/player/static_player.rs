//! [`StaticPlayer`], an animated svg playing with its sound on a page with no
//! runtime.
use crate::prelude::*;
use beet_ui::prelude::*;

/// `<StaticPlayer src="pictures/splash.bsx" folder="assets/splash"/>`: the
/// document `src` played as the files its derivations wrote into `folder`,
/// on a page with no runtime: the css form of its animated svg placed inline
/// (`<AnimatedSvgDerivation animation=SvgAnimation::Css/>` writes
/// `<folder>/<src stem>.svg`), and its sound and cues
/// (`<AudioMixDerivation/>` writes `<src stem>.ogg` and `<src stem>.vtt`) as
/// an `<audio>` and its captions track, with a play button and a seek
/// slider.
///
/// ```html
/// <StaticPlayer src="pictures/splash.bsx" folder="assets/splash"/>
/// ```
///
/// Its script holds the picture to the sound: every clock of the svg,
/// SMIL's and each css animation's, is paused and seeked each frame to the
/// time heard, eased toward it while it plays and snapped to it on a pause
/// or a seek. It draws the captions itself from the track's `cuechange`,
/// since an `<audio>` shows none, and starts on a person's press, never on
/// load. The picture follows the page's theme, its tones the theme's
/// variables. Until it is played or sought it shows its [`PlayerPoster`],
/// and with reduced motion its finished picture, which pressing play undoes
/// along with the file's own `prefers-reduced-motion` query.
///
/// Where the page has a runtime, shown on a live surface, the same
/// declaration plays from its baked timeline instead ([`BakedPlayer`]), from
/// the time the static form was at, its sound on the `speaker` it names. Its
/// document is a lazy reference ([`ReflectLazyReferences`]), so what it needs,
/// a runtime among them, never reaches the page, which stays static until
/// something else boots it.
#[template]
pub fn StaticPlayer(
	/// The document played, its picture its outermost `<svg>`.
	src: Option<DocPath>,
	/// The folder its derived svg, sound and cues are in.
	folder: Option<FwdPath>,
	/// What it shows before it is played or sought, its end by default.
	poster: Option<PlayerPoster>,
	/// The device its runtime form plays its sound on, by name, ie
	/// `default`, opened only as the runtime adopts it, so a page served or
	/// shown with no runtime opens none. With none named the runtime form
	/// plays on a [`Speaker`] declared above it, else silent.
	speaker: Option<SmolStr>,
) -> Result<impl Bundle> {
	let (Some(src), Some(folder)) = (src, folder) else {
		bevybail!("`<StaticPlayer>` names its document `src` and its `folder`");
	};
	let stem = src.file_stem()?;
	let file = |extension: &str| folder.try_join(format!("{stem}.{extension}"));
	let svg = DocPath::from(file("svg")?);
	let audio = format!("/{}", file("ogg")?);
	let cues = format!("/{}", file("vtt")?);
	let script = include_str!("./static_player.js");
	let poster = poster.unwrap_or_default();
	rsx! {
		<figure data-poster={poster.name()} {(PlayerDocument(src), poster, OnSpawn::insert_option(speaker.map(PlayerSpeaker)))}>
			<InlineSvg src={svg}/>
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
			<audio src={audio} preload="auto" {StaticForm}>
				<track kind="captions" src={cues}/>
			</audio>
			<script {StaticForm}>{script}</script>
		</figure>
	}
	.xok()
}

/// The document a [`StaticPlayer`] plays, on its `<figure>`, which a runtime
/// builds and plays from its baked timeline ([`BakedPlayer`]).
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct PlayerDocument(pub DocPath);

/// What a [`StaticPlayer`] shows before it is played or sought, on its
/// `<figure>`: a page arriving on an empty first frame shows nothing, so a
/// splash shows the picture it ends on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub enum PlayerPoster {
	/// Its finished picture, as reduced motion shows it.
	#[default]
	End,
	/// Its first frame.
	Start,
}

impl PlayerPoster {
	/// Its name, the `<figure>`'s `data-poster`, which the static form's
	/// script reads.
	pub fn name(&self) -> &'static str {
		match self {
			Self::End => "end",
			Self::Start => "start",
		}
	}
}

/// The device a [`StaticPlayer`]'s runtime form plays on, by name, on its
/// `<figure>`, declared as a [`Speaker`] there once a [`BakedPlayer`]
/// adopts it.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct PlayerSpeaker(pub SmolStr);

/// Marks a [`StaticPlayer`]'s play button, which a [`BakedPlayer`] answers.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PlayerToggle;

/// Marks a [`StaticPlayer`]'s seek slider, its [`Value`] seconds, which a
/// [`BakedPlayer`] follows and moves, and opens at as a mount adopts the
/// time the static form left it at.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PlayerSeek;

/// Marks what only a page with no runtime plays, the `<audio>` and the
/// script, which a [`BakedPlayer`] removes.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct StaticForm;

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A world building players.
	fn world() -> World {
		world_ext::ui_app()
			.add_plugins(VectorPlugin)
			.world_mut()
			.xmap(core::mem::take)
	}

	/// The page a player of `garden.bsx` builds beside its derived svg.
	async fn page(markup: &str) -> String {
		let mut world = world();
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("assets/garden/garden.svg"),
				r#"<svg viewBox="0 0 2 2"><circle r="1"/></svg>"#,
			)
			.await
			.unwrap();
		let body = BsxParser::body(&world, markup).unwrap();
		let root = world.spawn_template(body).unwrap().insert(store).id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// The derived svg is placed inline beside the sound and cues its
	/// derivation wrote, the controls and the script holding them together.
	#[beet_core::test]
	async fn places_the_derived_files() {
		page(r#"<StaticPlayer src="garden.bsx" folder="assets/garden"/>"#)
			.await
			.xref()
			.xpect_contains(r#"<figure data-poster="end">"#)
			.xpect_contains(r#"viewBox="0 0 2 2""#)
			.xpect_contains("<figcaption")
			.xpect_contains(
				r#"<audio src="/assets/garden/garden.ogg" preload="auto">"#,
			)
			.xpect_contains(
				r#"<track kind="captions" src="/assets/garden/garden.vtt""#,
			)
			.xpect_contains(r#"type="range""#)
			.xpect_contains(r#"value="0""#)
			.xpect_contains(">Play</button>")
			.xpect_contains("svg.getAnimations({ subtree: true })")
			// never on load
			.xnot()
			.xpect_contains("autoplay");
	}

	/// The speaker a player names waits on its `<figure>` for a runtime to
	/// adopt it, declaring no [`Speaker`] where it is only served.
	#[cfg(feature = "player")]
	#[beet_core::test]
	fn holds_its_speaker_for_a_runtime() {
		let mut world = world();
		let body = BsxParser::body(
			&world,
			r#"<StaticPlayer src="garden.bsx" folder="assets/garden" speaker="default"/>"#,
		)
		.unwrap();
		let figure = world.spawn_template(body).unwrap().id();
		world
			.get::<PlayerSpeaker>(figure)
			.xpect_eq(Some(&PlayerSpeaker("default".into())));
		world
			.query_filtered::<(), With<beet_av::prelude::Speaker>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
	}

	/// A player naming no folder fails its build.
	#[beet_core::test]
	fn names_its_files() {
		let mut world = world();
		let body =
			BsxParser::body(&world, r#"<StaticPlayer src="garden.bsx"/>"#)
				.unwrap();
		let Err(err) = world.spawn_template(body) else {
			panic!("a player naming no folder built");
		};
		err.to_string()
			.xpect_contains("names its document `src` and its `folder`");
	}
}
