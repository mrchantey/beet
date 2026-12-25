//! Decorations: post-parse annotations every surface's layout and paint read.
//!
//! These attach extra components to existing element entities rather than
//! splicing nodes into the parsed document, so the same tree drives both the
//! visitor and the surface renderers.
use crate::prelude::*;
use crate::style::BoxStyle;
use crate::style::Display;
use crate::style::LayoutStyle;
use crate::style::ListStyle;
use crate::style::VisualStyle;
use crate::style::properties::ListStyleProp;
use beet_core::prelude::*;
use beet_net::prelude::RecordParamsFault;
use beet_net::prelude::RecordParamsStale;

/// An OSC-8 hyperlink target attached to an `<a>` or `<img>` element.
///
/// Populated by [`apply_hyperlinks`] in the [`PostParseTree`](crate::prelude::PostParseTree)
/// schedule and threaded through the inline flow onto each glyph's [`Cell`], so
/// the stdout buffer wraps the run in an OSC-8 sequence. The live TUI does not
/// emit it (it captures the mouse, so the terminal can't action links); there
/// clicks route through the runtime instead.
#[derive(Debug, Clone, Component)]
pub struct Hyperlink(pub SmolStr);

/// Generated leading content for an element, the terminal equivalent of a CSS
/// `::before` marker: list bullets/numbers, blockquote bars, the `<hr>` rule,
/// and `<img>` alt text.
///
/// Computed by [`apply_markers`] from the element's structural context without
/// mutating the parsed document. The inline flow emits it as the element's
/// first run; a block leaf like `<hr>` paints it as its sole text.
///
/// Markers are a general extension point: any system in the
/// [`DecorateSet`](crate::prelude::DecorateSet) may insert a [`Marker`] to add
/// generated content.
#[derive(Debug, Clone, Component)]
pub struct Marker(pub SmolStr);

/// Marks a [`Marker`] [`apply_markers`] led with a record's state, its
/// failure's kind, its url's fault, `unsaved` or its url's staleness, so the
/// label goes once the record reads, is saved or its url says it.
#[derive(Debug, Clone, Component)]
pub(crate) struct RecordMarker;

/// Width of the `<hr>` rule, matching the legacy visitor renderer.
const HR_RULE: &str = "────────────────────";

/// Attach a [`Hyperlink`] to every `<a>` (from `href`), `<img>` (from `src`),
/// and `<iframe>` element so the inline flow can emit OSC-8 links.
///
/// An embedded `<iframe>` can't render in the terminal, so it collapses to a
/// link: its [`Marker`] (see [`iframe_marker`]) carries the title text and this
/// hyperlink its destination, preferring the `alt-src` (a normal watch URL) over
/// the embed-only `src`.
pub(crate) fn apply_hyperlinks(mut commands: Commands, elements: ElementQuery) {
	for view in elements.iter() {
		let url = match view.tag() {
			"a" => view.attribute_string("href"),
			"img" => view.attribute_string("src"),
			"iframe" => iframe_url(&view),
			_ => continue,
		};
		if !url.is_empty() {
			commands.entity(view.entity).insert(Hyperlink(url.into()));
		}
	}
}

/// Attach a [`Marker`] to elements that carry generated content:
/// `<li>` (bullet/number), `<hr>` (rule), `<img>` (alt text), `<select>`
/// (its selected option's label) and the `<input>`s the terminal draws rather
/// than types into ([`input_marker`]): a checkbox's `[x]`/`[ ]` box, a range's
/// track and a color's swatch.
/// The `<blockquote>` callout draws its own thick left border via the box model,
/// so no per-paragraph quote bar is added. An element bound to a record whose
/// read failed leads with the failure's kind in brackets, ie `[invalid]`, one
/// whose url does not read with its fault's, ie `[malformed]`, a listed row
/// with where its record lives, ie `[changed]`, one a draft holds unsaved
/// with `[unsaved]` and one its url no longer says with why, ie
/// `[overflow]`, after any marker of its own, the terminal's mark where the
/// web has the record's classes ([`RecordFailure::classes`],
/// [`RecordParamsFault::classes`], [`RowMark::class`],
/// [`UnsavedRecord::CLASS`], [`RecordParamsStale::classes`]).
pub(crate) fn apply_markers(
	mut commands: Commands,
	ruleset: RuleSetQuery,
	elements: ElementQuery,
	parents: Query<&ChildOf>,
	tags: Query<&Element>,
	children: Query<&Children>,
	// a `<select>`'s own Value (its edited selection); element-borne, so the
	// ElementQuery's text-node value query cannot see it.
	values: Query<&Value, With<Element>>,
	records: Query<(
		Option<&RecordFailure>,
		Option<&RecordParamsFault>,
		Option<&RowMark>,
		Has<UnsavedRecord>,
		Option<&RecordParamsStale>,
		Has<RecordMarker>,
	)>,
) {
	for view in elements.iter() {
		let marker = match view.tag() {
			"li" => list_marker(
				view.entity,
				&ruleset,
				&parents,
				&tags,
				&children,
				&elements,
			),
			"hr" => Some(HR_RULE.into()),
			"img" => Some(img_marker(&view)),
			"iframe" => Some(iframe_marker(&view)),
			"select" => Some(select_marker(&view, &elements, &values)),
			"input" => input_marker(&view),
			_ => None,
		};
		let (failure, fault, row_mark, unsaved, stale, record_marked) = records
			.get(view.entity)
			.unwrap_or((None, None, None, false, None, false));
		let state = match (failure, fault) {
			(Some(failure), _) => Some(failure.kind.to_string()),
			(None, Some(fault)) => Some(fault.kind.as_str().to_string()),
			(None, None) => None,
		}
		.into_iter()
		.chain(row_mark.map(|mark| mark.as_str().to_string()))
		.chain(unsaved.then(|| "unsaved".to_string()))
		.chain(stale.map(|stale| stale.kind.as_str().to_string()))
		.collect::<Vec<_>>();
		let state = (!state.is_empty()).then(|| state.join(", "));
		match (marker, state) {
			(marker, Some(state)) => {
				commands.entity(view.entity).insert((
					Marker(
						format!("{}[{state}] ", marker.unwrap_or_default())
							.into(),
					),
					RecordMarker,
				));
			}
			(Some(marker), None) => {
				commands
					.entity(view.entity)
					.insert(Marker(marker))
					.remove::<RecordMarker>();
			}
			(None, None) if record_marked => {
				commands
					.entity(view.entity)
					.remove::<(Marker, RecordMarker)>();
			}
			(None, None) => {}
		}
	}
}

/// Draw internal column dividers for a `.table-vertical-borders` table on the
/// terminal. The web does this with an adjacent-sibling rule in
/// `browser_overrides.css`, which the charcell cascade can't express (no
/// sibling combinator, only child/descendant), so here every cell but the first
/// in its row gets a left border mirroring its own bottom rule — the dividers
/// fall between columns, matching the web.
pub(crate) fn apply_table_vertical_borders(
	elements: ElementQuery,
	children: Query<&Children>,
	mut box_styles: Query<&mut BoxStyle>,
) {
	for view in elements.iter() {
		if view.tag() != "table"
			|| !view.contains_class_name(&classes::TABLE_VERTICAL_BORDERS)
		{
			continue;
		}
		let mut rows = Vec::new();
		collect_cell_rows(view.entity, &elements, &children, &mut rows);
		for row in rows {
			for &cell in row.iter().skip(1) {
				if let Ok(mut box_style) = box_styles.get_mut(cell) {
					box_style.border.left = box_style.border.bottom;
					box_style.border_left = box_style.border_bottom;
				}
			}
		}
	}
}

/// Collect a table's rows as lists of cell entities (`<td>`/`<th>`), in column
/// order, descending through the `<thead>`/`<tbody>`/`<tr>` wrappers. A *row* is
/// any node whose direct children are cells, mirroring the table layout pass.
fn collect_cell_rows(
	entity: Entity,
	elements: &ElementQuery,
	children: &Query<&Children>,
	rows: &mut Vec<Vec<Entity>>,
) {
	let Ok(kids) = children.get(entity) else {
		return;
	};
	let is_cell = |entity: Entity| {
		elements
			.get(entity)
			.is_ok_and(|view| TableGrid::is_cell_tag(view.tag()))
	};
	let cells: Vec<Entity> = kids.iter().filter(|&kid| is_cell(kid)).collect();
	if cells.is_empty() {
		for kid in kids.iter() {
			collect_cell_rows(kid, elements, children, rows);
		}
	} else {
		rows.push(cells);
	}
}

/// Generic `<details>` disclosure on the terminal, mirroring the web's native
/// collapse. A closed details (no `open` attribute) hides everything but its
/// `<summary>` and marks the caret pointing right (`▸`); an open one keeps its
/// body and points the caret down (`▾`).
///
/// A plain `<details>` gets a left caret [`Marker`] on its summary; a sidebar
/// group (`SIDEBAR_GROUP`) carries its own caret, whose glyph the cascade picks
/// by the `open` attribute, so it is left alone. Either way the body collapses
/// when closed, so the disclosure is interactive on both — driven by
/// [`toggle_details_on_click`].
pub(crate) fn apply_disclosure(
	mut commands: Commands,
	elements: Query<(Entity, &Element)>,
	class_q: Query<&Classes>,
	attributes: ElementQuery,
	children: Query<&Children>,
	mut layouts: Query<&mut LayoutStyle>,
) {
	for (details, element) in &elements {
		if element.tag() != "details" {
			continue;
		}
		let is_sidebar = class_q.get(details).is_ok_and(|class_set| {
			class_set.contains_name(&classes::SIDEBAR_GROUP)
		});
		// its presence, like HTML
		let open = attributes
			.get(details)
			.is_ok_and(|details| details.attribute("open").is_some());
		let Ok(kids) = children.get(details) else {
			continue;
		};
		for child in kids.iter() {
			let is_summary = elements
				.get(child)
				.is_ok_and(|(_, element)| element.tag() == "summary");
			if is_summary {
				if !is_sidebar {
					let caret = if open { "▾ " } else { "▸ " };
					commands.entity(child).insert(Marker(caret.into()));
				}
			} else if !open {
				// collapse the body out of layout; the cascade restores its display
				// on reopen (see `toggle_details_on_click`).
				if let Ok(mut layout) = layouts.get_mut(child) {
					layout.display = Display::None;
				}
			}
		}
	}
}

/// Observer: clicking a `<summary>` toggles its `<details>` open/closed, the
/// terminal stand-in for the web's native disclosure (which the charcell target
/// has no built-in toggle for).
///
/// A click that travelled through an `<a>` inside the summary is a link
/// activation (a sidebar branch route) and navigates instead, so only the caret
/// or a plain-summary click toggles. The cascade re-resolves the subtree,
/// restoring the collapsed body's display when it reopens.
#[cfg(feature = "tui")]
pub(crate) fn toggle_details_on_click(
	ev: On<crate::prelude::PointerUp>,
	elements: Query<(Entity, &Element)>,
	parents: Query<&ChildOf>,
	mut attributes: ElementQueryMut,
) {
	let summary = ev.event_target();
	if !elements
		.get(summary)
		.is_ok_and(|(_, element)| element.tag() == "summary")
	{
		return;
	}
	// a click through an inner `<a>` navigates; the caret/plain summary toggles.
	if click_through_link(
		ev.original_event_target(),
		summary,
		&elements,
		&parents,
	) {
		return;
	}
	let Some(details) = nearest_details(summary, &elements, &parents) else {
		return;
	};
	if let Ok(mut details) = attributes.get_mut(details) {
		details.toggle_attribute("open");
	}
}

/// Whether the path from `start` up to `summary` passes through an `<a>`, ie the
/// click landed on a link nested in the summary.
#[cfg(feature = "tui")]
fn click_through_link(
	start: Entity,
	summary: Entity,
	elements: &Query<(Entity, &Element)>,
	parents: &Query<&ChildOf>,
) -> bool {
	let mut current = start;
	loop {
		if current == summary {
			return false;
		}
		if elements.get(current).is_ok_and(|(_, el)| el.tag() == "a") {
			return true;
		}
		match parents.get(current) {
			Ok(parent) => current = parent.parent(),
			Err(_) => return false,
		}
	}
}

/// The nearest `<details>` ancestor of `summary`.
#[cfg(feature = "tui")]
fn nearest_details(
	summary: Entity,
	elements: &Query<(Entity, &Element)>,
	parents: &Query<&ChildOf>,
) -> Option<Entity> {
	let mut current = summary;
	while let Ok(parent) = parents.get(current) {
		let parent = parent.parent();
		if elements
			.get(parent)
			.is_ok_and(|(_, el)| el.tag() == "details")
		{
			return Some(parent);
		}
		current = parent;
	}
	None
}

/// The bullet (`• `) or number (`N. `) prefix for a list item, from its parent
/// list's kind and the item's position among its `<li>` siblings.
fn list_marker(
	li: Entity,
	ruleset: &RuleSetQuery,
	parents: &Query<&ChildOf>,
	tags: &Query<&Element>,
	children: &Query<&Children>,
	elements: &ElementQuery,
) -> Option<SmolStr> {
	// `list-style-type: none` (inherited, eg set on an ancestor `<nav>`) strips
	// the marker, so navigation lists read as links rather than bullets.
	if ruleset
		.resolve(li, ListStyleProp, &mut default())
		.is_some_and(|style| style == ListStyle::None)
	{
		return None;
	}

	let parent = parents.get(li).ok()?.0;
	match tags.get(parent).ok()?.tag() {
		"ul" => Some("• ".into()),
		"ol" => {
			let start = elements
				.get_as::<OrderedListView>(parent)
				.map(|view| view.start)
				.unwrap_or(1);
			let index = children
				.get(parent)
				.ok()
				.and_then(|siblings| {
					siblings
						.iter()
						.filter(|&entity| {
							tags.get(entity)
								.map(|el| el.tag() == "li")
								.unwrap_or(false)
						})
						.position(|entity| entity == li)
				})
				.unwrap_or(0);
			Some(format!("{}. ", start + index).into())
		}
		_ => None,
	}
}

/// The closed `<select>` control's text: the selected option's label plus a
/// dropdown caret. The selected option matches the select's edited [`Value`],
/// falling back to the first option (the browser's default selection).
fn select_marker(
	view: &ElementView,
	elements: &ElementQuery,
	values: &Query<&Value, With<Element>>,
) -> SmolStr {
	let selected = values
		.get(view.entity)
		.ok()
		.and_then(|value| value.as_str().ok())
		.unwrap_or_default();
	let options = elements
		.iter_descendants_inclusive(view.entity)
		.filter(|child| child.tag() == "option")
		.collect::<Vec<_>>();
	let label = options
		.iter()
		.find(|option| {
			!selected.is_empty() && option.option_value() == selected
		})
		.or_else(|| options.first())
		.map(ElementView::option_label)
		.unwrap_or_default();
	format!("{label} ▾").into()
}

/// Cells a range `<input>`'s track spans, its thumb included.
const SLIDER_TRACK_CELLS: usize = 16;

/// The swatch a color `<input>` paints, in the color it holds
/// ([`apply_color_swatches`]).
const COLOR_SWATCH: &str = "██";

/// The marker of an `<input>` the terminal has no native control for, so its
/// state *is* the text: a checkbox's box from its
/// [`checked`](ElementView::checked) state, a range's track with its thumb
/// where its value sits ([`RangeInput::fraction`]), and a color's swatch.
/// `None` for every other input type, which paints its value as an editable
/// textbox instead.
fn input_marker(view: &ElementView) -> Option<SmolStr> {
	if let Some(checked) = view.checkbox() {
		return Some(match checked {
			true => "[x]".into(),
			false => "[ ]".into(),
		});
	}
	if let Some(range) = RangeInput::of(view) {
		let thumb = (range.fraction(view.value)
			* (SLIDER_TRACK_CELLS - 1) as f64)
			.xmap(math_ext::round) as usize;
		return (0..SLIDER_TRACK_CELLS)
			.map(|cell| match cell.cmp(&thumb) {
				core::cmp::Ordering::Less => '━',
				core::cmp::Ordering::Equal => '●',
				core::cmp::Ordering::Greater => '─',
			})
			.collect::<String>()
			.xmap(SmolStr::from)
			.xsome();
	}
	(view.attribute_string("type") == "color").then(|| COLOR_SWATCH.into())
}

/// Paint each color `<input>`'s swatch in the color it holds, a hex
/// string, over whatever foreground the cascade gave it. A value that is no
/// hex color keeps the cascade's, so a half typed hex never blanks it.
pub(crate) fn apply_color_swatches(
	elements: ElementQuery,
	mut styles: Query<&mut VisualStyle>,
) {
	for view in elements.iter().filter(|view| {
		view.tag() == "input" && view.attribute_string("type") == "color"
	}) {
		let Some(color) = view
			.value
			.and_then(|value| value.as_str().ok())
			.and_then(|hex| Srgba::hex(hex).ok())
			.map(Color::Srgba)
		else {
			continue;
		};
		if let Ok(mut style) = styles.get_mut(view.entity)
			&& style.foreground != Some(color)
		{
			style.foreground = Some(color);
		}
	}
}

/// The `[image]:`-prefixed placeholder text for an image, using the alt text and
/// falling back to the `src`. The prefix tells the reader what the link is and is
/// part of the clickable link region.
fn img_marker(view: &ElementView) -> SmolStr {
	let alt = view.attribute_string("alt");
	if alt.is_empty() {
		format!("[image]: {}", view.attribute_string("src")).into()
	} else {
		format!("[image]: {alt}").into()
	}
}

/// The `[iframe]:`-prefixed link text for an `<iframe>` collapsed to an anchor:
/// its `title`, falling back to the destination URL when untitled. The prefix
/// tells the reader what the link is and is part of the clickable link region.
fn iframe_marker(view: &ElementView) -> SmolStr {
	let title = view.attribute_string("title");
	if title.is_empty() {
		format!("[iframe]: {}", iframe_url(view)).into()
	} else {
		format!("[iframe]: {title}").into()
	}
}

/// The destination URL for an `<iframe>` link: the `alt-src` (a normal watch
/// URL) if present, else the embed-only `src`.
fn iframe_url(view: &ElementView) -> String {
	let alt_src = view.attribute_string("alt-src");
	if alt_src.is_empty() {
		view.attribute_string("src").to_string()
	} else {
		alt_src.to_string()
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Render to plain text, collapsing the flex buffer to trimmed lines.
	fn render(bundle: impl Bundle) -> String {
		FlexBuffer::render_oneshot_plain(40, bundle).trim_lines()
	}

	/// Whether each `<li>` in `world` carries a [`Marker`].
	fn li_markers(world: &mut World) -> Vec<bool> {
		world
			.query::<(&Element, Has<Marker>)>()
			.iter(world)
			.filter(|(element, _)| element.tag() == "li")
			.map(|(_, has_marker)| has_marker)
			.collect()
	}

	/// Decorations are for a charcell surface to paint, so a world with none
	/// (an html render) decorates nothing until one exists.
	#[beet_core::test]
	fn decorates_only_with_a_surface() {
		let mut world = CharcellPlugin::world();
		world.spawn(rsx! { <ul><li>"alpha"</li></ul> });
		world.run_schedule(PostParseTree);
		li_markers(&mut world).xpect_eq(vec![false]);
		world.spawn(FlexBuffer::new(10));
		world.run_schedule(PostParseTree);
		li_markers(&mut world).xpect_eq(vec![true]);
	}

	#[beet_core::test]
	fn unordered_list_bullets() {
		render(rsx! { <ul><li>"alpha"</li><li>"beta"</li></ul> })
			.xpect_contains("• alpha")
			.xpect_contains("• beta");
	}

	#[beet_core::test]
	fn ordered_list_numbers() {
		render(rsx! { <ol><li>"first"</li><li>"second"</li></ol> })
			.xpect_contains("1. first")
			.xpect_contains("2. second");
	}

	/// A list opens at its `start`, written as a number or as markup's text.
	#[beet_core::test]
	fn ordered_list_starts_where_it_says() {
		render(rsx! { <ol start="2"><li>"second"</li><li>"third"</li></ol> })
			.xpect_contains("2. second")
			.xpect_contains("3. third");
		render(rsx! { <ol start=4><li>"fourth"</li></ol> })
			.xpect_contains("4. fourth");
	}

	/// The per-paragraph quote bar is gone: a quoted paragraph carries no `▌`
	/// prefix (the callout's thick left border is drawn by the box model instead).
	#[beet_core::test]
	fn blockquote_has_no_paragraph_bar() {
		render(rsx! { <blockquote><p>"quoted text"</p></blockquote> })
			.xpect_contains("quoted text")
			.xnot()
			.xpect_contains("▌");
	}

	/// A box paints its state: its value when it holds one, else its authored
	/// `checked`, so a parsed `- [x]` paints ticked, beside its label.
	#[beet_core::test]
	fn checkbox_paints_its_state() {
		render(rsx! { <p><input type="checkbox" checked/>" parsed"</p> })
			.xpect_contains("[x] parsed");
		render(rsx! {
			<p><input type="checkbox" checked {Value::Bool(false)}/>" unticked"</p>
		})
		.xpect_contains("[ ] unticked");
		render(
			rsx! { <p><input type="checkbox" {Value::Bool(true)}/>" ticked"</p> },
		)
		.xpect_contains("[x] ticked");
	}

	#[beet_core::test]
	fn thematic_break_rule() {
		render(rsx! { <hr/> }).xpect_contains("────");
	}

	/// A closed `<details>` collapses its body and shows a right-pointing caret,
	/// the terminal equivalent of the web's native collapsed disclosure.
	#[beet_core::test]
	fn closed_details_collapses_with_caret() {
		render(rsx! {
			<details><summary>"Summary"</summary><p>"Body"</p></details>
		})
		.xpect_contains("▸ Summary")
		.xnot()
		.xpect_contains("Body");
	}

	/// An open `<details>` keeps its body and shows a down-pointing caret.
	#[beet_core::test]
	fn open_details_expands_with_caret() {
		render(rsx! {
			<details open><summary>"Summary"</summary><p>"Body"</p></details>
		})
		.xpect_contains("▾ Summary")
		.xpect_contains("Body");
	}

	/// An element bound to a record whose read failed leads with the
	/// failure's kind.
	#[beet_core::test]
	fn a_failed_record_leads_with_its_kind() {
		let failure = RecordFailure::new(
			RecordId::parse("org.beet.beetmania.todo/self").unwrap(),
			Owner::User,
			RecordFailureKind::Invalid,
			"done: expected bool, got string",
		);
		render(rsx! { <p {failure}>"plant"</p> })
			.xpect_contains("[invalid] plant");
	}

	/// An element a draft holds unsaved leads with `[unsaved]`.
	#[beet_core::test]
	fn an_unsaved_record_leads_with_its_mark() {
		render(rsx! { <p {UnsavedRecord}>"plant"</p> })
			.xpect_contains("[unsaved] plant");
	}

	#[beet_core::test]
	fn image_alt_text() {
		render(rsx! { <img src="image.png" alt="alt text"/> })
			.xpect_contains("[image]: alt text");
	}

	/// An `<iframe>` collapses to its `[iframe]:`-prefixed `title` as an OSC-8
	/// link targeting the `alt-src` (a normal watch URL) rather than the
	/// embed-only `src`.
	#[beet_core::test]
	fn iframe_renders_as_titled_link() {
		let out = FlexBuffer::render_oneshot(40, rsx! {
			<iframe
				src="https://www.youtube.com/embed/abc123"
				alt-src="https://youtu.be/abc123"
				title="My Talk"
			/>
		});
		out.xpect_contains("[iframe]: My Talk")
			// OSC-8 hyperlink to the watch URL, not the embed URL
			.xpect_contains("\x1b]8;;https://youtu.be/abc123\x1b\\")
			.xnot()
			.xpect_contains("embed");
	}

	/// The OSC-8 link region covers only the title glyphs, not the row-filling
	/// padding, so the terminal's hyperlink underline ends at the text rather than
	/// running to the page edge. Inspecting the link map directly catches the
	/// defect even when trailing padding would otherwise trim away on render.
	#[beet_core::test]
	fn iframe_link_ends_at_title() {
		let mut world = CharcellPlugin::world();
		let root = world
			.spawn((FlexBuffer::new(40), rsx! {
				<iframe src="https://example.com/clip" title="My Talk"/>
			}))
			.id();
		world.run_schedule(PostParseTree);
		let buffer = world.entity_mut(root).take::<FlexBuffer>().unwrap();
		// "[iframe]: My Talk" is 17 cols, left-aligned: the link covers cols 0..17.
		buffer
			.link_at(UVec2::new(16, 0))
			.xpect_eq(Some("https://example.com/clip"));
		buffer.link_at(UVec2::new(17, 0)).xpect_eq(None);
		buffer.link_at(UVec2::new(39, 0)).xpect_eq(None);
	}

	/// Without an `alt-src` the link falls back to the `src`.
	#[beet_core::test]
	fn iframe_link_falls_back_to_src() {
		FlexBuffer::render_oneshot(40, rsx! {
			<iframe src="https://example.com/clip" title="Clip"/>
		})
		.xpect_contains("\x1b]8;;https://example.com/clip\x1b\\");
	}

	#[beet_core::test]
	fn nested_list_indented() {
		// the outer item's marker sits in a left gutter, so its nested list is
		// inset one marker-width, indenting the nested bullet under the label.
		let out = FlexBuffer::render_oneshot_plain(40, rsx! {
			<ul><li>"top"<ul><li>"nested"</li></ul></li></ul>
		});
		out.lines()
			.map(|line| line.trim_end())
			.filter(|line| !line.is_empty())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["• top", "  • nested"]);
	}
}

#[cfg(all(test, feature = "tui"))]
mod disclosure_test {
	use crate::prelude::*;
	use crate::render::charcell::test_host::TestHost;
	use crate::style::material::classes;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	/// The first element with `tag` in the host tree.
	fn element_by_tag(host: &mut TestHost, tag: &str) -> Entity {
		host.app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(host.app.world())
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// Trigger a `PointerUp` on `entity`, as the hit-test would on a click.
	fn click(host: &mut TestHost, entity: Entity) {
		let pointer = host.app.world_mut().spawn_empty().id();
		host.app
			.world_mut()
			.entity_mut(entity)
			.trigger(PointerUp::new(pointer));
		host.step();
		host.step();
	}

	/// Clicking a plain `<details>` summary toggles it open and closed: the body
	/// shows/hides and the caret flips, both reversibly.
	#[beet_core::test]
	fn click_summary_toggles_details() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		host.spawn_content(rsx! {
			<details><summary>"More"</summary><p>"Body text"</p></details>
		});
		host.step();
		// closed by default: caret points right, body hidden.
		host.frame_plain().as_str().xpect_contains("▸ More");
		host.frame_plain().xnot().xpect_contains("Body text");

		// click the summary: opens — caret down, body shown.
		let summary = element_by_tag(&mut host, "summary");
		click(&mut host, summary);
		host.frame_plain().as_str().xpect_contains("▾ More");
		host.frame_plain().xpect_contains("Body text");

		// click again: collapses back (the cascade restored the body, now hidden).
		click(&mut host, summary);
		host.frame_plain().as_str().xpect_contains("▸ More");
		host.frame_plain().xnot().xpect_contains("Body text");
	}

	/// A `<details>` is reachable and operable by keyboard: Tab focuses its
	/// summary and Enter toggles it.
	///
	/// The demo's edit mode is a disclosure, so a summary Tab skipped made the
	/// headline feature mouse-only.
	#[beet_core::test]
	fn tab_and_enter_toggle_details() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		host.spawn_content(rsx! {
			<details><summary>"More"</summary><p>"Body text"</p></details>
		});
		host.step();
		host.step();
		host.frame_plain().xnot().xpect_contains("Body text");

		// Tab reaches the summary ...
		host.send_input(b"\t");
		host.step();
		host.step();
		let summary = element_by_tag(&mut host, "summary");
		host.app
			.world()
			.entity(summary)
			.contains::<Focus>()
			.xpect_true();
		// ... and Enter opens it, through the same PointerUp the click path fires
		host.send_input(b"\r");
		host.step();
		host.step();
		host.frame_plain().xpect_contains("Body text");
	}

	/// A styled disclosure collapses every one of its several children, which is
	/// the shape a generated form takes: each row of a nested struct is its own
	/// `<label>`, and the material rule set gives a `<label>` a display of its
	/// own for the cascade to restore.
	#[beet_core::test]
	fn click_summary_collapses_every_styled_child() {
		let mut host = TestHost::sized(UVec2::new(40, 16));
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.spawn_content(rsx! {
			<form>
				<details open>
					<summary>"Row"</summary>
					<label>"first"<TextField/></label>
					<label>"second"<TextField/></label>
				</details>
			</form>
		});
		host.step();
		host.step();
		host.frame_plain()
			.as_str()
			.xpect_contains("first")
			.xpect_contains("second");

		let summary = element_by_tag(&mut host, "summary");
		click(&mut host, summary);
		host.frame_plain()
			.as_str()
			.xpect_contains("▸ Row")
			.xnot()
			.xpect_contains("first");
		host.frame_plain().xnot().xpect_contains("second");
	}

	/// Clicking a sidebar group's caret collapses and expands it, the cascade
	/// showing the caret's right glyph rather than a left marker, and nothing
	/// rewriting the scene: the web, rendering the same scene, rotates the
	/// down glyph instead, so a rewrite here once reached the web rotated
	/// (`▲`).
	#[beet_core::test]
	fn click_caret_toggles_sidebar_group() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		// the caret's glyphs are the material sidebar rules' to pick
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.spawn_content(rsx! {
			<details {Classes::new([classes::SIDEBAR_GROUP])} open>
				<summary {Classes::new([classes::SIDEBAR_SUMMARY])}>
					<span {Classes::new([classes::SIDEBAR_LABEL])}>"Group"</span>
					{crate::widgets::sidebar_caret_glyphs()}
				</summary>
				<ul {Classes::new([classes::SIDEBAR_LIST])}><li>"Child link"</li></ul>
			</details>
		});
		host.step();
		// open: caret down, child visible. No left marker.
		host.frame_plain()
			.as_str()
			.xpect_contains("▾")
			.xpect_contains("Child link")
			.xnot()
			.xpect_contains("▸");
		host.frame_plain().xnot().xpect_contains("▾ Group");

		// click the caret span: collapses — caret right, child gone.
		let caret = host
			.app
			.world_mut()
			.query::<(Entity, &Classes)>()
			.iter(host.app.world())
			.find(|(_, class_set)| {
				class_set.contains_name(&classes::SIDEBAR_CARET)
			})
			.map(|(entity, _)| entity)
			.unwrap();
		click(&mut host, caret);
		host.frame_plain()
			.as_str()
			.xpect_contains("▸")
			.xnot()
			.xpect_contains("▾");
		host.frame_plain().xnot().xpect_contains("Child link");
		// the scene's glyphs are as authored, both of them
		let mut glyphs = host
			.app
			.world_mut()
			.query::<&Value>()
			.iter(host.app.world())
			.filter_map(|value| value.as_str().ok().map(str::to_string))
			.filter(|text| text.contains(['▾', '▸']))
			.collect::<Vec<_>>();
		glyphs.sort();
		glyphs.xpect_eq(vec![" ▸".to_string(), " ▾".to_string()]);
	}
}
