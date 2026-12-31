#[allow(unused)]
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "style")]
use beet_net::prelude::*;

/// The charcell targets' own render params, which every scene route takes
/// through its render params, read by [`AnsiTermRenderer`] and
/// [`CharcellRenderer`] alike.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub struct CharcellParams {
	/// The width a charcell render lays out at, in columns, `--cols=80`;
	/// unset, the process terminal's width, 80 when there is none. Set it
	/// and a render is the same on every machine.
	pub cols: Option<u32>,
}

#[cfg(feature = "style")]
impl CharcellParams {
	/// Paint the tree rooted at `entity` into a [`FlexBuffer`] as wide as
	/// `request` asks ([`cols`](Self::cols)).
	///
	/// Styles were resolved when the tree was parsed, so this re-runs the
	/// [`PostParseTree`] schedule to decorate and paint the freshly inserted
	/// buffer, a no-op in a world with no [`CharcellPlugin`], leaving the
	/// buffer blank.
	pub fn paint(
		world: &mut World,
		entity: Entity,
		request: &RequestParts,
	) -> Result<FlexBuffer> {
		let width = request
			.parse_params::<Self>()?
			.cols
			.unwrap_or_else(|| terminal_ext::size().x)
			.max(1);
		world.entity_mut(entity).insert(FlexBuffer::new(width));
		let _ = world.try_run_schedule(PostParseTree);
		world
			.entity_mut(entity)
			.take::<FlexBuffer>()
			.ok_or_else(|| bevyhow!("the flex buffer was removed mid paint"))
	}
}

/// Renders an entity tree as plain text laid out as a terminal paints it
/// ([`MediaType::Charcell`]): the [`AnsiTermRenderer`]'s layout, every row a
/// line ending at its last glyph, with no escape sequence, so the same page at the same
/// [`cols`](CharcellParams::cols) is byte identical on every machine. The form
/// a review diffs and an agent reads a page in.
///
/// The world needs a [`CharcellPlugin`], as the [`AnsiTermRenderer`]'s does.
#[cfg(feature = "style")]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CharcellRenderer;

#[cfg(feature = "style")]
impl DocRenderer for CharcellRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Charcell] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		cx.check_accepts(&[MediaType::Charcell])?;
		let body = CharcellParams::paint(cx.world, cx.entity, cx.request)?
			.view()
			.text();
		MediaBytes::new_string(MediaType::Charcell, body).xok()
	}
}

#[cfg(feature = "style")]
impl Installer for CharcellRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

#[cfg(test)]
#[cfg(all(feature = "style", feature = "markdown"))]
mod test {
	use super::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;

	/// `md` parsed in a charcell world, rendered as plain charcell for
	/// `request`.
	#[cfg(feature = "scene")]
	fn render(md: &str, request: RequestParts) -> String {
		let mut app = App::new();
		app.add_plugins((CharcellPlugin, RenderPlugin));
		let entity = app.world_mut().spawn_empty().id();
		let bytes = MediaBytes::new_markdown(md);
		ParseContext::new(&mut app.world_mut().entity_mut(entity), &bytes)
			.parse()
			.unwrap();
		DocRenderers::render(
			app.world_mut(),
			entity,
			&request.with_accept(MediaType::Charcell),
		)
		.unwrap()
		.to_string()
	}

	/// A plain charcell render holds the glyphs and no escape sequence.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn renders_plain_glyphs() {
		render("# Borscht\n\nA *beet* soup", RequestParts::default())
			.xpect_contains("Borscht")
			.xpect_contains("A beet soup")
			.xnot()
			.xpect_contains("\x1b");
	}

	/// A terminal runs none of a page's scripts, so it shows what the page has
	/// for a reader who runs none, and never the script.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn shows_what_is_for_no_script() {
		render(
			"<noscript>needs a browser</noscript>\n\n<script>let beet;</script>",
			RequestParts::default(),
		)
		.xpect_contains("needs a browser")
		.xnot()
		.xpect_contains("let beet");
	}

	/// A page's text is a guest's to write, so its control and bidi characters
	/// must not reach the terminal: the glyphs render, the escape, delete and
	/// right-to-left override are gone, and the rest of a would-be escape
	/// sequence is left as the inert text it is.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn a_page_cannot_carry_an_escape_to_the_terminal() {
		let rendered = render(
			"a\u{1b}[31mRED\u{1b}[0m\u{7f}\u{202e}done",
			RequestParts::default(),
		);
		rendered.contains("a[31mRED[0mdone").xpect_true();
		rendered.contains('\u{1b}').xpect_false();
		rendered.contains('\u{7f}').xpect_false();
		rendered.contains('\u{202e}').xpect_false();
	}

	/// `--cols` sets the layout width, so a long line wraps at it rather than
	/// at the terminal's.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn cols_sets_the_width() {
		let line = "beet ".repeat(20);
		let narrow =
			render(&line, RequestParts::default().with_param("cols", "20"));
		narrow
			.lines()
			.all(|row| row.chars().count() <= 20)
			.xpect_true();
		narrow.lines().count().xpect_greater_than(2);
	}
}
