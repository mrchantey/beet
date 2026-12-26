#![cfg_attr(rustfmt, rustfmt_skip)]
//! Default presentation rules for prose HTML elements.
//!
//! These are beet's user agent stylesheet, a browser's own defaults:
//! emphasis is italic, links are underlined, headings are spaced blocks, and
//! no color assumes a scheme. They are plain [`Rule`]s keyed on tag
//! selectors in the [`UserAgent`](RuleOrigin::UserAgent) origin, so all
//! styling flows through the single [`RuleSet`] cascade and every author
//! rule outranks them, on the web too, where they serialize in
//! `@layer user-agent`. A default the web's reset overrides there (a block's
//! gap, a link's underline) is restated by a theme as its own. Registered
//! by [`StylePlugin`] so they are present when [`resolve_styles`] runs in the
//! [`PostParseTree`] schedule.

use crate::style::properties::*;
use crate::prelude::*;
use crate::style::Display;
use crate::style::ListStyle;
use crate::style::Length;
use crate::style::Spacing;
use crate::style::*;
use beet_core::prelude::*;

/// CSS's `gray`, a browser's color for a rule, readable on either scheme.
fn gray() -> Color { Color::srgb_u8(128, 128, 128) }

/// One blank row below a block, separating it from the next (the `\n\n` between
/// markdown blocks). `li` items stay tight, so they opt out.
fn block_gap() -> Spacing {
	Spacing {
		bottom: Length::Rem(1.),
		..Spacing::DEFAULT
	}
}

/// All default prose element rules, in cascade order, each in the
/// [`UserAgent`](RuleOrigin::UserAgent) origin: as a browser's own defaults,
/// every author rule outranks them whatever its specificity.
///
/// Each rule also declares its `display` so the charcell layout treats prose
/// structure correctly: headings/paragraphs/lists/quotes/code blocks flow as
/// blocks, while emphasis/links/inline code flow inline.
pub(crate) fn default_element_rules() -> Vec<Rule> {
	user_agent_rules()
		.into_iter()
		.map(|rule| rule.with_origin(RuleOrigin::UserAgent))
		.collect()
}

/// The rules of [`default_element_rules`], before their origin is set.
fn user_agent_rules() -> Vec<Rule> {
	vec![
		non_visual_rule(),
		// ── Block structure ──
		block_spaced(&["p", "ul", "ol"]),
		block(&["div"]),
		// a list item is block-level on both targets but keeps its web marker via
		// `display: list-item` (the charcell decorator draws the marker itself).
		list_item(&["li"]),
		// disclosure: a `<details>` is a block, its `<summary>` a clickable
		// header showing the web's open/closed marker (`list-item`), the
		// pointer cursor on the header only. Generic so any disclosure lays out
		// the same on both targets; the sidebar layers its own caret on top.
		block(&["details"]),
		list_item(&["summary"]).with_value(CursorProp, Cursor::Pointer),
		// navigation lists carry no markers (the sidebar is nav, not prose). CSS
		// `list-style-type` is inherited, so `none` on the `<nav>` strips bullets
		// from every list item inside it on both targets — the charcell decorator
		// reads the resolved value, the web honors it directly.
		nav_list_style(),
		// headings are plain spaced blocks: the web keeps its native bold, the
		// terminal-only accent hue comes from `classes::terminal_headings`, and
		// the charcell wide-glyph render (fullwidth/block, `FontScale`) hardcodes
		// bold itself, so no user-agent weight is set here.
		block_spaced(&["h1", "h2", "h3", "h4", "h5", "h6"]),
		blockquote(),
		// no color on code, as in a browser: a theme or the syntax highlighter
		// colors it for its scheme
		block_spaced(&["pre"]).with_canonical(WhiteSpace::Pre),
		block_spaced(&["hr"]).with_value(ForegroundColor, gray()),
		// ── Inline formatting ──
		bold(&["strong", "b"]),
		italic(&["em", "i"]),
		strikethrough(&["del", "s"]),
		inline(&["code"]),
		inline(&["span"]),
		// the remaining inline text-level tags carry no special default look
		// beyond flowing inline; without this they default to `display: block`
		// and break onto their own full-width line mid-sentence.
		inline(&[
			"mark", "small", "sub", "sup", "q", "cite", "abbr", "time",
			"samp", "kbd", "var", "dfn", "data", "bdi", "bdo", "wbr",
		]),
		// inserted text mirrors deleted text, underlined rather than struck
		inline(&["ins", "u"]).with_canonical(DecorationLine::underline()),
		link(),
		// an `<img>` that can't render in the terminal falls back to its alt
		// placeholder as a link (the charcell decorator gives it a `Marker` +
		// `Hyperlink`), so it styles, hovers, and clicks like an `<a>`. The link
		// color comes from the theme token (`link_fallback_prose`,
		// `colors::Primary`); only the underline is a user-agent default here.
		// Terminal-gated: on the web an `<img>` is its picture, never a link, and on
		// a surface of pixels a block of its own, loaded or not. A
		// raster-backed `<img>` overlays this with its block box (the `graphics`
		// rule below) and is likewise its picture, not a link.
		inline(&["img"])
			.with_media(MediaQuery::Terminal)
			.with_canonical(DecorationLine::underline()),
		// an embedded `<iframe>` can't render in the terminal; the charcell
		// decorator collapses it to a titled OSC-8 link (its `Marker` text +
		// `Hyperlink`, painted as a link by `paint_text`), underlined as a block
		// on its own line. Web serializes the real iframe and ignores this.
		block_spaced(&["iframe"]).with_canonical(DecorationLine::underline()),
		// a closed `<select>` shows only its value label (a charcell `Marker`);
		// its options never lay out, the select dropdown spawning its own rows.
		// The web's native select needs its options visible.
		Rule::tags(&["option", "optgroup"])
			.with_media(MediaQuery::Painted)
			.with_canonical(Display::None),
		// a checkbox is its box, ie `[x]`, read on its label's line: inline
		// where beet paints it whether or not it holds a value yet, a parsed `- [x]`
		// carrying its `checked` attribute alone. The web lays out its native
		// control.
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::tag("input"),
				Selector::Attribute {
					key: "type".into(),
					value: Some(Value::str("checkbox")),
				},
			]))
			.with_media(MediaQuery::Painted)
			.with_canonical(Display::Inline),
		// a hidden input is a form's field and never its content, as a
		// browser lays it out natively
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::tag("input"),
				Selector::Attribute {
					key: "type".into(),
					value: Some(Value::str("hidden")),
				},
			]))
			.with_media(MediaQuery::Painted)
			.with_canonical(Display::None),
		// an inline `<svg>` is a picture the web paints and a char grid cannot;
		// its `<text>` would otherwise flow as prose. A diagram figure replaces
		// its svg with text or a raster before this is reached (`formats/mermaid`).
		Rule::tags(&["svg"])
			.with_media(MediaQuery::Terminal)
			.with_canonical(Display::None),
		// an `<img>`, or an inline `<svg>`, backed by a kitty-graphics raster
		// (the attach system sets the `graphics` state) gets its own block box
		// sized by the raster; the inline alt-text presentation applies
		// everywhere else.
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::AnyOf(vec![Selector::tag("img"), Selector::tag("svg")]),
				Selector::state(graphics_state()),
			]))
			.with_media(MediaQuery::Terminal)
			.with_canonical(Display::Block),
		// last, so it wins the tie with a later tag rule's `display`
		hidden_attribute_rule(),
	]
}

/// User-agent rule removing an element with the HTML `hidden` attribute from
/// the layout of a surface beet paints: no rect, so it neither paints nor takes a click, and Tab
/// skips it (`focusables_in_order`).
///
/// The painted twin of the web reset's `[hidden]` rule (`preflight.css`),
/// which also honors `hidden="until-found"`, so the web keeps its own. As a
/// user agent default any author `display` outranks it, as in a browser, so
/// a theme repeats it as its own rule, ending its set so it wins the
/// specificity tie with a later class declaring `display` (`.grid`).
pub(crate) fn hidden_attribute_rule() -> Rule {
	Rule::new()
		.with_selector(Selector::attribute("hidden", None))
		.with_media(MediaQuery::Painted)
		.with_canonical(Display::None)
}

/// User-agent rule removing metadata and scripting tags
/// ([`RenderTreeQuery::METADATA_TAGS`]) from layout via `display: none`, so
/// visual renderers omit them.
///
/// The embedded-media and vector tags ([`RenderTreeQuery::EMBEDDED_TAGS`]) a
/// text walk also skips are visual on the web, so they are *not* hidden here;
/// the terminal collapses an `<iframe>` to a link ([`default_element_rules`])
/// and hides an `<svg>` through its own terminal-gated rule, so they render on
/// the web but not the terminal.
///
/// Kept separate from the prose [`default_element_rules`] so theme rule sets (eg
/// Material) can include it without pulling in prose props that need their own
/// CSS resolvers.
pub(crate) fn non_visual_rule() -> Rule {
	Rule::tags(RenderTreeQuery::METADATA_TAGS).with_canonical(Display::None)
}

/// A rule forcing `display: block` on the given tags.
fn block(tags: &[&str]) -> Rule {
	Rule::tags(tags).with_canonical(Display::Block)
}

/// A rule forcing `display: list-item` on the given tags, so the web keeps the
/// element's list marker. Charcell lays it out as a block.
fn list_item(tags: &[&str]) -> Rule {
	Rule::tags(tags).with_canonical(Display::ListItem)
}

/// `<nav>` strips list markers from its descendant lists (inherited
/// `list-style-type: none`), so navigation reads as links, not a bulleted list.
fn nav_list_style() -> Rule {
	Rule::tags(&["nav"]).with_canonical(ListStyle::None)
}

/// A `display: block` rule that also reserves a [`block_gap`] below, separating
/// the element from the following block.
fn block_spaced(tags: &[&str]) -> Rule {
	block(tags).with_value(MarginProp, block_gap())
}

/// A rule forcing `display: inline` on the given tags.
fn inline(tags: &[&str]) -> Rule {
	Rule::tags(tags).with_canonical(Display::Inline)
}

fn bold(tags: &[&str]) -> Rule {
	inline(tags).with_canonical(FontWeight::Bold)
}

fn italic(tags: &[&str]) -> Rule {
	inline(tags).with_canonical(FontStyle::Italic)
}

fn strikethrough(tags: &[&str]) -> Rule {
	inline(tags).with_canonical(DecorationLine::line_through())
}

// the user-agent hyperlink color is a plain fallback for token-less renders; the
// Material theme overrides it with its `Primary` accent token, see `link_prose`
// (and `link_fallback_prose` for the terminal's `<img>`/`<iframe>` link fallbacks).
fn link() -> Rule {
	inline(&["a"])
		.with_value(ForegroundColor, Color::srgb(0., 0., 0.502))
		.with_canonical(DecorationLine::underline())
}

// A `blockquote` is a block with the usual gap below; its callout look (lifted
// surface, primary left rule) comes from the theme's `blockquote_prose` rule.
fn blockquote() -> Rule {
	block_spaced(&["blockquote"])
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::Display;
	use crate::style::LayoutStyle;
	use beet_core::prelude::*;

	/// A `hidden` element leaves terminal layout, even one whose class declares
	/// its own `display` (`.grid`): the attribute rule ends the rule set, so it
	/// wins the specificity tie.
	#[beet_core::test]
	fn hidden_attribute_removes_from_layout() {
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		)
			.into_world();
		let root = world
			.spawn_template(rsx! {
				<main>
					<div {Classes::new([classes::GRID])} hidden>"Docs"</div>
					<div {Classes::new([classes::GRID])}>"Blog"</div>
				</main>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Buffer::new(UVec2::new(80, 24)).into_double_buffer());
		world.run_schedule(beet_core::prelude::PostParseTree);
		world
			.entity(root)
			.get::<Children>()
			.unwrap()
			.iter()
			.map(|div| {
				world.entity(div).get::<LayoutStyle>().unwrap().display
					== Display::None
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![true, false]);
	}

	/// A hidden input leaves terminal layout, its value no text, while a text
	/// input stays.
	#[beet_core::test]
	fn hidden_input_removes_from_layout() {
		let mut world = (
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			crate::style::material::MaterialStylePlugin::default(),
		)
			.into_world();
		let root = world
			.spawn_template(rsx! {
				<form>
					<input type="hidden" name="plan" value="chat"/>
					<input type="text" name="note"/>
				</form>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Buffer::new(UVec2::new(80, 24)).into_double_buffer());
		world.run_schedule(beet_core::prelude::PostParseTree);
		world
			.entity(root)
			.get::<Children>()
			.unwrap()
			.iter()
			.map(|input| {
				world.entity(input).get::<LayoutStyle>().unwrap().display
					== Display::None
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![true, false]);
	}
}
