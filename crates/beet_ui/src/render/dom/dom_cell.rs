//! A table cell a person types in, by the browser's own editing.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use wasm_bindgen::JsCast;

/// The `contenteditable` cell of an [`EditableCell`]: the browser owns its
/// text, its caret and its IME while the focus is in it, and the world mirrors
/// what it holds into the [`CellEdit`]'s draft, as a control's value is.
///
/// The browser swaps, splits and drops text nodes as it edits, so each read
/// binds the draft's entity to whichever node holds the text now, and the
/// caret is kept where the person left it across any write of the world's.
pub(super) struct DomCell(web_sys::HtmlElement);

impl DomCell {
	/// The cells beet makes a person's to type in.
	const SELECTOR: &'static str = "td[contenteditable=\"plaintext-only\"],\
		th[contenteditable=\"plaintext-only\"]";

	/// The cell `target` is or is inside.
	pub(super) fn of(target: &web_sys::EventTarget) -> Option<Self> {
		target
			.dyn_ref::<web_sys::Element>()?
			.closest(Self::SELECTOR)
			.ok()
			.flatten()?
			.dyn_into::<web_sys::HtmlElement>()
			.ok()
			.map(Self)
	}

	/// The cell `ev` was dispatched on.
	pub(super) fn of_event(ev: &web_sys::Event) -> Option<Self> {
		Self::of(&ev.target()?)
	}

	/// What the cell reads as, on one line, the no-break spaces a browser
	/// types at the end of one as the spaces they were.
	fn text(&self) -> String {
		self.0
			.text_content()
			.unwrap_or_default()
			.replace(['\u{a0}', '\n', '\r'], " ")
	}

	/// Within the browser's dispatch of the focus: the cell's own formula in
	/// place of its answer, the caret after it, so a key pressed before the
	/// world's next frame is typed into the source.
	pub(super) fn show_source(&self) {
		if let Some(source) = self
			.0
			.get_attribute(html_ext::FORMULA_ATTRIBUTE)
			.map(|source| html_ext::typed_formula(&source))
			&& self.text() != source.as_str()
		{
			match self.only_text() {
				Some(text) => text.set_data(&source),
				None => self.0.set_text_content(Some(&source)),
			}
		}
		self.set_caret(u32::MAX);
	}

	/// The text node that is all the cell holds.
	fn only_text(&self) -> Option<web_sys::Text> {
		let first = self.0.first_child()?;
		match first.next_sibling() {
			Some(_) => None,
			None => first.dyn_into().ok(),
		}
	}

	/// How far into the cell's text the caret is, in the browser's own units,
	/// `None` where it is elsewhere.
	pub(super) fn caret(&self) -> Option<u32> {
		let selection = document_ext::window().get_selection().ok()??;
		let (node, offset) =
			(selection.focus_node()?, selection.focus_offset());
		if !self.0.contains(Some(&node)) {
			return None;
		}
		let range = document_ext::document().create_range().ok()?;
		range.select_node_contents(&self.0).ok()?;
		range.set_end(&node, offset).ok()?;
		String::from(range.to_string())
			.encode_utf16()
			.count()
			.xmap(|len| Some(len as u32))
	}

	/// Puts the caret `offset` into the cell's text, or at its end.
	fn set_caret(&self, offset: u32) {
		let Ok(Some(selection)) = document_ext::window().get_selection() else {
			return;
		};
		match self.only_text() {
			Some(text) => selection
				.collapse_with_offset(Some(&text), offset.min(text.length()))
				.ok(),
			None => selection.collapse(Some(&self.0)).ok(),
		};
	}

	/// Writes `data` into `text`, the caret staying where it was in a cell the
	/// focus is in.
	pub(super) fn write_text(text: &web_sys::Text, data: &str) {
		let cell = text
			.parent_element()
			.and_then(|parent| Self::of(&parent))
			.filter(Self::is_focused);
		let caret = cell.as_ref().and_then(Self::caret);
		text.set_data(data);
		if let (Some(cell), Some(caret)) = (cell, caret) {
			cell.set_caret(caret);
		}
	}

	fn is_focused(&self) -> bool {
		self.0
			.owner_document()
			.and_then(|document| document.active_element())
			.is_some_and(|active| active == *self.0)
	}

	/// Mirrors what the cell holds into the draft of the `entity` it paints.
	pub(super) fn mirror(&self, world: &mut World, entity: Entity) {
		let Some(draft_entity) =
			world.get::<CellEdit>(entity).map(CellEdit::text)
		else {
			return;
		};
		let draft = self.text();
		world.with_state::<CellDraftQuery, _>(|mut drafts| {
			drafts.type_draft(entity, &draft);
		});
		// an empty cell holds no text node until the next key, whatever the
		// browser put in it to keep its line
		if draft.is_empty() {
			return;
		}
		let text = match self.only_text() {
			Some(text) => text,
			None => {
				let caret = self.caret().unwrap_or(u32::MAX);
				self.0.set_text_content(Some(&draft));
				self.set_caret(caret);
				let Some(text) = self.only_text() else {
					return;
				};
				text
			}
		};
		if world
			.get::<DomNode>(draft_entity)
			.is_none_or(|bound| *bound.get() != **text)
		{
			DomNode::stamp(&text, draft_entity);
			world
				.entity_mut(draft_entity)
				.insert(DomNode::node(web_sys::Node::from(text)));
		}
	}

	/// What a person typed in this served cell before the world existed, the
	/// served text put back for the world to adopt.
	///
	/// The page's own script ([`PreBoot`]) kept what was served as it showed
	/// the source, `None` where the cell was never typed in.
	pub(super) fn typed_before_boot(
		element: &web_sys::Element,
	) -> Option<TypedCell> {
		let key = PreBoot::SERVED.into();
		let served = js_sys::Reflect::get(element, &key).ok()?.as_string()?;
		let cell = Self::of(element)?;
		let typed = TypedCell {
			text: cell.text(),
			caret: cell.caret(),
			is_focused: cell.is_focused(),
		};
		js_sys::Reflect::delete_property(element, &key).ok();
		cell.0.set_text_content(Some(&served));
		Some(typed)
	}
}

/// What a person typed in a cell before the world existed.
pub(super) struct TypedCell {
	text: String,
	caret: Option<u32>,
	is_focused: bool,
}

impl TypedCell {
	/// Types it into the `entity` the cell now paints, still being typed in
	/// where the document's focus is in it, else committed.
	pub(super) fn write(self, world: &mut World, entity: Entity) {
		if !world.entity(entity).contains::<EditableCell>() {
			return;
		}
		world.entity_mut(entity).insert(Focus);
		world.with_state::<CellDraftQuery, _>(|mut drafts| {
			drafts.type_draft(entity, &self.text);
		});
		if !self.is_focused {
			world.entity_mut(entity).remove::<Focus>();
			return;
		}
		// the document shows the draft at once, for its caret to stand in
		let cell = world
			.get::<DomNode>(entity)
			.and_then(DomNode::element)
			.and_then(|element| DomCell::of(element));
		if let Some(cell) = cell {
			match cell.only_text() {
				Some(text) => text.set_data(&self.text),
				None => cell.0.set_text_content(Some(&self.text)),
			}
			cell.set_caret(self.caret.unwrap_or(u32::MAX));
			cell.mirror(world, entity);
		}
	}
}

/// Observer: a cell the focus left has none of the document's either, and holds
/// the one node its text paints as, whatever the browser put beside it or in
/// its place.
pub(super) fn settle_left_cell(
	ev: On<Remove<CellEdit>>,
	edits: Query<&CellEdit>,
	nodes: Query<&DomNode>,
) {
	let (Ok(edit), Ok(cell)) = (edits.get(ev.entity), nodes.get(ev.entity))
	else {
		return;
	};
	let Some(element) = cell.element() else {
		return;
	};
	if cell.is_active()
		&& let Some(element) = element.dyn_ref::<web_sys::HtmlElement>()
	{
		element.blur().ok();
	}
	if let Ok(text) = nodes.get(edit.text())
		&& (element.first_child().as_ref() != Some(text.get())
			|| element.last_child().as_ref() != Some(text.get()))
	{
		element.replace_children_with_node_1(text.get());
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use super::*;

	/// A table of two costs, computed and typed in.
	fn table() -> (App, Entity) {
		let mut app = dom_app();
		app.add_plugins((crate::style::StylePlugin, FormulaPlugin));
		let host = build(&mut app, rsx! {
			<table {EditableCells}><tbody>
				<tr><td>"3"</td><td data-formula="A1 * 2"/></tr>
				<tr><td>"5"</td><td data-formula="A2 * 2"/></tr>
			</tbody></table>
		});
		// its keys are its surface's, which the mount root is
		let page = element(app.world_mut(), "table");
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		app.update();
		(app, host)
	}

	/// The `index`th cell under `target`, in reading order.
	fn cell(target: &web_sys::Element, index: u32) -> web_sys::HtmlElement {
		target
			.query_selector_all("td")
			.unwrap()
			.item(index)
			.unwrap()
			.dyn_into()
			.unwrap()
	}

	fn text(target: &web_sys::Element, index: u32) -> String {
		cell(target, index).text_content().unwrap()
	}

	/// Runs one of the browser's own editing commands where the caret is.
	fn command(name: &str, text: &str) {
		js_sys::eval(&format!("document.execCommand({name:?},false,{text:?})"))
			.unwrap()
			.as_bool()
			.unwrap()
			.xpect_true();
	}

	fn is_active(target: &web_sys::Element, index: u32) -> bool {
		document_ext::document().active_element()
			== Some(cell(target, index).into())
	}

	/// The focus shows the source as it lands, what is typed goes in at the
	/// caret, which a frame leaves be, and Enter commits and goes down.
	#[beet_core::test(browser)]
	fn a_formula_is_typed_over() {
		let (mut app, host) = table();
		let target = paint(&mut app, host);
		text(&target, 1).xpect_eq("6");
		cell(&target, 1).focus().unwrap();
		text(&target, 1).xpect_eq("=A1 * 2");
		app.update();
		DomCell(cell(&target, 1)).set_caret(1);
		command("insertText", "1 + ");
		app.update();
		text(&target, 1).xpect_eq("=1 + A1 * 2");
		DomCell(cell(&target, 1)).caret().xpect_eq(Some(5));
		let enter = keydown("Enter");
		cell(&target, 1).dispatch_event(&enter).unwrap();
		enter.default_prevented().xpect_true();
		app.update();
		app.update();
		text(&target, 1).xpect_eq("7");
		is_active(&target, 3).xpect_true();
		text(&target, 3).xpect_eq("=A2 * 2");
		// the space bar types, whatever it activates elsewhere
		let space = keydown(" ");
		cell(&target, 3).dispatch_event(&space).unwrap();
		space.default_prevented().xpect_false();
	}

	/// Enter in the last row leaves the table, the document's focus with it.
	#[beet_core::test(browser)]
	fn the_last_row_is_left() {
		let (mut app, host) = table();
		let target = paint(&mut app, host);
		cell(&target, 2).focus().unwrap();
		app.update();
		command("insertText", "0");
		cell(&target, 2).dispatch_event(&keydown("Enter")).unwrap();
		app.update();
		app.update();
		text(&target, 2).xpect_eq("50");
		is_active(&target, 2).xpect_false();
	}

	/// A phone's on-screen Enter, which names no code, ends the line as a
	/// board's does.
	#[beet_core::test(browser)]
	fn an_on_screen_enter_ends_the_line() {
		let (mut app, host) = table();
		let target = paint(&mut app, host);
		cell(&target, 2).focus().unwrap();
		app.update();
		command("insertText", "0");
		let init = web_sys::KeyboardEventInit::new();
		init.set_key("Enter");
		init.set_bubbles(true);
		init.set_cancelable(true);
		let enter = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(
			"keydown", &init,
		)
		.unwrap();
		cell(&target, 2).dispatch_event(&enter).unwrap();
		enter.default_prevented().xpect_true();
		app.update();
		app.update();
		text(&target, 2).xpect_eq("50");
		is_active(&target, 2).xpect_false();
	}

	/// A cell emptied and typed in again, whose text node the browser
	/// replaced, still holds one text, and Escape puts back the first.
	#[beet_core::test(browser)]
	fn an_emptied_cell_is_typed_in() {
		let (mut app, host) = table();
		let target = paint(&mut app, host);
		let first = cell(&target, 0);
		first.focus().unwrap();
		app.update();
		command("selectAll", "");
		command("delete", "");
		app.update();
		command("insertText", "4");
		command("insertText", "0");
		app.update();
		text(&target, 0).xpect_eq("40");
		first.dispatch_event(&keydown("Escape")).unwrap();
		app.update();
		text(&target, 0).xpect_eq("3");
		DomCell(first.clone()).set_caret(u32::MAX);
		command("insertText", "0");
		first.blur().unwrap();
		app.update();
		app.update();
		text(&target, 0).xpect_eq("30");
		text(&target, 1).xpect_eq("60");
		first.child_nodes().length().xpect_eq(1);
	}

	/// What was typed before the world existed is still being typed in once it
	/// does, over a page adopted as served.
	#[beet_core::test(browser)]
	fn what_was_typed_before_boot_is_kept() {
		let (mut app, host) = table();
		let target = serve(&mut app, host);
		install_pre_boot();
		cell(&target, 1).focus().unwrap();
		text(&target, 1).xpect_eq("=A1 * 2");
		command("insertText", " + 1");
		let adoption = adopt(&mut app, host, &target);
		adoption.replaced.xpect_eq(0);
		text(&target, 1).xpect_eq("=A1 * 2 + 1");
		is_active(&target, 1).xpect_true();
		command("insertText", "0");
		app.update();
		cell(&target, 1).blur().unwrap();
		app.update();
		app.update();
		text(&target, 1).xpect_eq("16");
	}
}
