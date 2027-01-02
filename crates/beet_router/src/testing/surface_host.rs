//! [`SurfaceHost`]: the vocabulary a case written once drives every surface
//! with.
use beet_core::prelude::*;
use bevy::input::keyboard::Key;

/// A surface an acceptance case drives: the vocabulary a case written once
/// needs on every surface. Generic rather than erased, so a case is an
/// `async fn` over `impl SurfaceHost` instantiated once per surface, and the
/// host's own methods stay reachable where a case inspects what only its
/// surface can.
///
/// Text is matched as a person reads it: a terminal's scaled headings folded
/// back to the text they were authored as, a browser's rendered text, and
/// no-break spaces as spaces on both.
#[allow(async_fn_in_trait)]
pub trait SurfaceHost {
	/// What tells one focused element from another: the entity on a surface
	/// whose world the suite holds, the element's form name or text in a
	/// browser.
	type Focus: core::fmt::Debug + PartialEq;
	/// Which surface this is, for the few expectations a case states per
	/// surface.
	const KIND: SurfaceKind;

	/// Navigate to `path` on the runtime, waiting for its page.
	async fn goto(&mut self, path: &str);
	/// Load the current page again as the next session would: a browser's
	/// page load, a terminal's process booted again over the same store, so
	/// what survives is what was written.
	async fn reload(&mut self);
	/// Step back through the history.
	async fn back(&mut self);
	/// The current address within the runtime, its path and query.
	async fn location(&mut self) -> String;
	/// Click the first element showing `text`.
	async fn click_text(&mut self, text: &str);
	/// Activate the element showing `text` as a page script does, with no
	/// pointer and the focus left where it is: an edit nobody's focused
	/// control made.
	async fn activate(&mut self, text: &str);
	/// Follow the link reading `text`.
	async fn click_link(&mut self, text: &str);
	/// Click into the first form control holding `value`, or showing it as
	/// its placeholder while empty, its caret at the end.
	async fn click_control(&mut self, value: &str);
	/// Click into the control the `nth` (0-based) label `label` names, a
	/// range's number box rather than its track, the caret at the end of
	/// its text.
	async fn click_control_of(&mut self, label: &str, nth: usize);
	/// Choose `option` in the last select showing `current`.
	async fn choose(&mut self, current: &str, option: &str);
	/// Choose `option` in the select the first label `label` names, typing
	/// to refine it as a keyboard user does.
	async fn choose_of(&mut self, label: &str, option: &str);
	/// Set the first color field showing `current`, a lowercase `#rrggbb`,
	/// to `next` as its user does: the picker on the web, its hex text
	/// field on the terminal.
	async fn set_color(&mut self, current: &str, next: &str);
	/// Type `text` into the focused element.
	async fn type_text(&mut self, text: &str);
	/// Press `key` on the focused element.
	async fn press(&mut self, key: Key);
	/// Press `key` with each of `held` down, ie `&[Key::Alt]` and an arrow.
	async fn chord(&mut self, held: &[Key], key: Key);
	/// Wait until the page shows `text`.
	async fn wait_for(&mut self, text: &str) {
		self.wait_for_count(text, 1).await
	}
	/// Wait until the page shows `text` at least `count` times.
	async fn wait_for_count(&mut self, text: &str, count: usize);
	/// Wait until the page shows each of `texts` in reading order, each
	/// after the one before it.
	async fn wait_for_in_order(&mut self, texts: &[&str]);
	/// Wait until the page no longer shows `text`.
	async fn wait_for_absence(&mut self, text: &str);
	/// Whether the page shows `text` now.
	async fn shows(&mut self, text: &str) -> bool {
		self.count_text(text).await > 0
	}
	/// How many times the page shows `text` now.
	async fn count_text(&mut self, text: &str) -> usize;
	/// How many `tag` elements the page holds.
	async fn count_tag(&mut self, tag: &str) -> usize;
	/// Wait until the page holds `count` elements of `tag`.
	async fn wait_for_tags(&mut self, tag: &str, count: usize);
	/// The url the first image whose alternative text is `alt` shows, ie
	/// a drawing's `data:` url, read for a change only a picture shows.
	async fn picture(&mut self, alt: &str) -> String;
	/// Wait until the first image whose alternative text is `alt` shows
	/// a url other than `from`, answering it.
	async fn wait_for_picture(&mut self, alt: &str, from: &str) -> String {
		poll_ext::poll_async_with(
			async || {
				let url = self.picture(alt).await;
				Ok(match url != from {
					true => ControlFlow::Break(url),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the picture {alt:?} never changed: {err}")
		})
	}
	/// Wait until the address the surface shows carries `needle`, ie a
	/// change a record's url writes.
	async fn wait_for_location(&mut self, needle: &str) {
		let mut last = String::new();
		poll_ext::poll_async_with(
			async || {
				last = self.location().await;
				Ok(match last.contains(needle) {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the address never carried {needle:?}, last {last:?}: {err}")
		})
	}
	/// The color the first text showing `text` is painted in, `None` where
	/// the surface paints it in its own default, read for a change of
	/// style no text shows, ie a theme's.
	async fn color_of(&mut self, text: &str) -> Option<Color>;
	/// Wait until the first text showing `text` is painted in a color other
	/// than `from`, answering it: a style its surface lands after the text
	/// shows, ie a tab's runtime laying its user's layer over the served
	/// page.
	async fn wait_for_recolor(
		&mut self,
		text: &str,
		from: Option<Color>,
	) -> Option<Color> {
		poll_ext::poll_async_with(
			async || {
				let color = self.color_of(text).await;
				Ok(match color != from {
					true => ControlFlow::Break(color),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(30),
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("{text:?} stayed painted in {from:?}: {err}")
		})
	}
	/// The element holding the keyboard focus.
	async fn focused(&mut self) -> Self::Focus;
	/// The form name or else the text of what holds the keyboard focus, the
	/// same on every surface, `None` where nothing on the page does.
	async fn focused_name(&mut self) -> Option<String>;
	/// Wait until what holds the keyboard focus is named `name`, as
	/// [`focused_name`](Self::focused_name) names it.
	async fn wait_for_focus(&mut self, name: &str) {
		let mut last = None;
		poll_ext::poll_async_with(
			async || {
				last = self.focused_name().await;
				Ok(match last.as_deref() == Some(name) {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Duration::from_secs(10),
			Duration::from_millis(50),
		)
		.await
		.unwrap_or_else(|err| {
			panic!("the focus never reached {name:?}, last {last:?}: {err}")
		})
	}
	/// The seed at `path` as the published store holds it: the store a
	/// terminal runs over, or the one a browser's page is served from, which
	/// its edits never reach.
	async fn stored(&self, path: &str) -> SeedDocument;
	/// Allow every fault saying `needle` the surface has reported, for a case
	/// whose steps pass through a state that warns or a refusal it asks for. A
	/// tab reports each warning and error, refused as it [closes](Self::close),
	/// and a surface painted in this process each error its world raised, which
	/// fails the test itself.
	fn allow_faults(&mut self, needle: &str);
	/// Close the surface and the runtime behind it, failing on anything it
	/// reported going wrong.
	async fn close(self);
}

/// Whether `page` shows each of `texts` in order, each after the end of the
/// one before it, read by the surface hosts.
#[cfg(any(
	feature = "tui",
	all(feature = "pixel", feature = "surface_input"),
	all(feature = "webdriver", not(target_arch = "wasm32"))
))]
pub(crate) fn shows_in_order(page: &str, texts: &[&str]) -> bool {
	texts
		.iter()
		.try_fold(0, |from, text| {
			page[from..].find(text).map(|idx| from + idx + text.len())
		})
		.is_some()
}

/// Which surface a [`SurfaceHost`] drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKind {
	/// A terminal over the store it was booted from: an edit writes the
	/// published store, and a click lands on the text under it.
	Terminal,
	/// The pixels a window shows, over the store they were booted from: as a
	/// terminal, but for the page being laid out in css px.
	Pixels,
	/// A browser tab: an edit writes its patches into the tab's own fork of
	/// the published store, and a click lands on an element.
	Browser,
}

/// Each case of a suite once per surface: a `terminal` and a `pixels` module
/// whose cases run in every test run, and a `browser` module whose cases are smoketests
/// needing the wasm runtime and a browser. Each surface is booted by the
/// suite's own `async fn` named after it, and each case is an `async fn`
/// over `impl` [`SurfaceHost`] beside them.
///
/// ```ignore
/// async fn terminal() -> TuiHost { .. }
/// async fn pixels() -> PixelHost { .. }
/// async fn browser() -> BrowserHost { .. }
/// async fn boots(mut host: impl SurfaceHost) { .. }
/// on_every_surface!(boots);
/// ```
#[macro_export]
macro_rules! on_every_surface {
	($($case:ident),* $(,)?) => {
		mod terminal {
			$(
				#[beet_core::test(timeout_ms = 120_000)]
				async fn $case() { super::$case(super::terminal().await).await }
			)*
		}
		mod pixels {
			$(
				#[beet_core::test(timeout_ms = 120_000)]
				async fn $case() { super::$case(super::pixels().await).await }
			)*
		}
		mod browser {
			$(
				#[beet_core::test(timeout_ms = 300_000)]
				#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
				async fn $case() { super::$case(super::browser().await).await }
			)*
		}
	};
}
pub use crate::on_every_surface;

#[cfg(all(
	test,
	any(
		feature = "tui",
		all(feature = "pixel", feature = "surface_input"),
		all(feature = "webdriver", not(target_arch = "wasm32"))
	)
))]
mod test {
	use super::*;

	#[beet_core::test]
	fn reads_texts_in_order() {
		shows_in_order("one two three", &["one", "three"]).xpect_true();
		shows_in_order("one two three", &["three", "one"]).xpect_false();
		shows_in_order("one", &["one", "one"]).xpect_false();
	}
}
