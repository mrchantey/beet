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
/// variables, and with reduced motion shows its finished picture until play
/// is pressed, which undoes the file's own `prefers-reduced-motion` query.
///
/// Where the page has a runtime, shown on a live surface, the same
/// declaration plays from its baked timeline instead ([`BakedPlayer`]).
#[template]
pub fn StaticPlayer(
	/// The document played, its picture its outermost `<svg>`.
	src: Option<DocPath>,
	/// The folder its derived svg, sound and cues are in.
	folder: Option<FwdPath>,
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
	rsx! {
		<figure {PlayerDocument(src)}>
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
					value="0"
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

/// Marks a [`StaticPlayer`]'s play button, which a [`BakedPlayer`] answers.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PlayerToggle;

/// Marks a [`StaticPlayer`]'s seek slider, its value seconds, which a
/// [`BakedPlayer`] follows and moves.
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
			.xpect_contains("<figure>")
			.xpect_contains(r#"viewBox="0 0 2 2""#)
			.xpect_contains("<figcaption")
			.xpect_contains(
				r#"<audio src="/assets/garden/garden.ogg" preload="auto">"#,
			)
			.xpect_contains(
				r#"<track kind="captions" src="/assets/garden/garden.vtt""#,
			)
			.xpect_contains(r#"type="range""#)
			.xpect_contains(">Play</button>")
			.xpect_contains("svg.getAnimations({ subtree: true })")
			// never on load
			.xnot()
			.xpect_contains("autoplay");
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
