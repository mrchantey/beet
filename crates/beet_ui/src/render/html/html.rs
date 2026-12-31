use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::VouchedScripts;

/// Renders an entity tree back to an HTML string via [`NodeVisitor`].
///
/// Supports pretty-printing with configurable indentation,
/// and void elements. A tree read from XML
/// writes back through the [`XmlRenderer`] instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtmlRenderer {
	buffer: String,
	/// If `Some`, creates newlines after open/close tags
	/// and indents children with the provided indentation.
	indent: Option<Indent>,
	/// Elements without a closing tag, whose children
	/// will be popped out to trailing siblings.
	void_elements: Vec<SmolStr>,
	/// Current indentation depth, used with `indent`.
	current_depth: usize,
	/// When `true`, escape special characters in text content and
	/// attribute values using [`html_ext::escape_text`] and
	/// [`html_ext::escape_attribute`] respectively.
	escape_html: bool,
	/// When `true` (the default), authoring comments (`<!-- note -->`) are
	/// stripped so they never leak into rendered output. Functional `bx`-prefixed
	/// anchors (`<!--bx-ref-->`) are always kept regardless.
	strip_comments: bool,
	/// Raw text elements whose children should not be HTML-escaped,
	/// per the HTML spec, ie `<script>`, `<style>`.
	raw_text_elements: Vec<SmolStr>,
	/// Tracks whether we are currently inside a raw text element.
	in_raw_text_element: bool,
	/// The value of the `<select>` being written, so the `<option>` it names
	/// is marked `selected`.
	select_value: Option<String>,
	/// The class each element carrying an [`InlineTokens`] wears, which the
	/// page's sheet declares its declarations under.
	inline_classes: HashMap<Entity, ClassName>,
	/// The keys each element's claim means, its `aria-keyshortcuts`, none with
	/// no style system.
	key_shortcuts: HashMap<Entity, String>,
	/// The keys each element claims an intent by, its
	/// [`KeyIntents::ATTRIBUTE`](crate::prelude::KeyIntents::ATTRIBUTE), on a
	/// page awaiting a runtime.
	key_intents: HashMap<Entity, String>,
	/// Each `<script>` of the page beet wrote.
	vouched_scripts: HashMap<Entity, VouchedScript>,
	/// Each of them written so far, in order.
	written_scripts: Vec<VouchedScript>,
	/// Whether one of them is being written, exactly as it stands: a space more
	/// is another program.
	in_vouched_script: bool,
	/// Where each node was written, kept only for a page a thin runtime may
	/// serve ([`ThinPage`]).
	nodes: Option<PageNodes>,
}

/// Indentation style for pretty-printing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Indent {
	Tabs(u8),
	Spaces(u8),
}

impl Default for Indent {
	fn default() -> Self { Self::Tabs(1) }
}

impl Indent {
	/// Produce the indentation string for a single level.
	fn unit(&self) -> String {
		match self {
			Indent::Tabs(count) => "\t".repeat(*count as usize),
			Indent::Spaces(count) => " ".repeat(*count as usize),
		}
	}
}

impl Default for HtmlRenderer {
	fn default() -> Self { Self::new() }
}

impl HtmlRenderer {
	pub fn new() -> Self {
		Self {
			buffer: String::new(),
			indent: None,
			void_elements: html_ext::element_names(html_ext::VOID_ELEMENTS),
			current_depth: 0,
			escape_html: true,
			strip_comments: true,
			raw_text_elements: html_ext::element_names(
				html_ext::RAW_TEXT_ELEMENTS,
			),
			in_raw_text_element: false,
			inline_classes: default(),
			key_shortcuts: default(),
			key_intents: default(),
			select_value: None,
			vouched_scripts: default(),
			written_scripts: default(),
			in_vouched_script: false,
			nodes: None,
		}
	}

	/// Enable pretty-printing with the default indentation (one tab).
	pub fn pretty(mut self) -> Self {
		self.indent = Some(Indent::default());
		self
	}

	/// Enable pretty-printing with custom indentation.
	pub fn with_indent(mut self, indent: Indent) -> Self {
		self.indent = Some(indent);
		self
	}

	/// Keep authoring comments (`<!-- note -->`) in the output rather than
	/// stripping them (the default). Functional `bx`-prefixed anchors are emitted
	/// either way.
	pub fn with_comments(mut self) -> Self {
		self.strip_comments = false;
		self
	}

	/// Enable HTML entity escaping for text content and attribute values.
	///
	/// When enabled, characters like `<`, `>`, `&`, `"` are replaced
	/// with their HTML entity equivalents in the output.
	pub fn with_escape_html(mut self) -> Self {
		self.escape_html = true;
		self
	}

	/// Override the set of void elements.
	pub fn with_void_elements(
		mut self,
		elements: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.void_elements = elements.into_iter().map(Into::into).collect();
		self
	}

	/// Consume the renderer and return the accumulated HTML string.
	pub fn into_string(self) -> String { self.buffer }

	/// Borrow the accumulated HTML string.
	pub fn as_str(&self) -> &str { &self.buffer }

	fn is_void_element(&self, name: &str) -> bool {
		let lower = name.to_ascii_lowercase();
		self.void_elements.iter().any(|el| *el == lower)
	}

	fn is_raw_text_element(&self, name: &str) -> bool {
		self.raw_text_elements.iter().any(|el| el == name)
	}

	fn is_pretty(&self) -> bool {
		self.indent.is_some() && !self.in_vouched_script
	}

	/// Where the nodes written are recorded, none where whitespace of its own
	/// is written between them.
	fn placed_nodes(&mut self) -> Option<&mut PageNodes> {
		match self.indent.is_some() {
			true => None,
			false => self.nodes.as_mut(),
		}
	}

	/// Whether the attribute `name` of a `tag` is left out for the script its
	/// `text` would run ([`html_ext::attribute_runs_script`]), saying so. A
	/// document writing one does not compile, but what a record or a script adds
	/// comes to a page already standing, which shows all else it holds.
	pub(crate) fn leaves_out(tag: &str, name: &str, text: &str) -> bool {
		html_ext::attribute_runs_script(tag, name, text).xtap(|runs| {
			if *runs {
				warn!(
					"left out the `{name}` of a `<{tag}>`: it would run a script in the page"
				);
			}
		})
	}

	/// Write ` key="value"`, or the bare ` key` of a boolean attribute.
	fn write_attribute(&mut self, key: &str, value: Option<&str>) {
		self.buffer.push(' ');
		self.buffer.push_str(key);
		if let Some(value) = value {
			self.buffer.push_str("=\"");
			match self.escape_html {
				true => {
					self.buffer.push_str(&html_ext::escape_attribute(value))
				}
				false => self.buffer.push_str(value),
			}
			self.buffer.push('"');
		}
	}

	/// Write what a page marked for a thin runtime boots by and is served from,
	/// at the end of its head, or of the page where it has none.
	fn write_thin_page(
		&mut self,
		world: &mut World,
		vouched: &mut VouchedScripts,
	) -> Result {
		let Some(nodes) = self.nodes.take() else {
			return Ok(());
		};
		let Some(page) = ThinPage::of_render(world, &nodes) else {
			return Ok(());
		};
		cfg_if! {
			if #[cfg(feature = "thin")] {
				let shortcuts = nodes
					.walked()
					.iter()
					.any(|entity| self.key_shortcuts.contains_key(entity));
				let scripts = page
					.scripts(world, &nodes, &self.inline_classes, shortcuts)?;
			} else {
				let scripts = page.scripts()?;
			}
		}
		let end = nodes.head_end().unwrap_or(self.buffer.len());
		let mut html = String::new();
		for script in scripts {
			if let Some(script) = script.vouched() {
				script.vouch(vouched)?;
			}
			html.push_str(&script.to_html());
		}
		self.buffer.insert_str(end, &html);
		Ok(())
	}

	/// Write indentation for the current depth (only in pretty mode).
	fn write_indent(&mut self) {
		if let Some(ref indent) = self.indent
			&& !self.in_vouched_script
		{
			let unit = indent.unit();
			for _ in 0..self.current_depth {
				self.buffer.push_str(&unit);
			}
		}
	}

	/// Write a newline (only in pretty mode).
	fn write_newline(&mut self) {
		if self.is_pretty() {
			self.buffer.push('\n');
		}
	}
}

impl NodeVisitor for HtmlRenderer {
	// html renderer visits every node
	fn skip_node(&mut self, cx: &VisitContext, _node: &NodeView) -> bool {
		if let Some(nodes) = &mut self.nodes {
			nodes.walk(cx.entity);
		}
		false
	}

	fn visit_doctype(&mut self, _cx: &VisitContext, doctype: &Doctype) {
		self.write_indent();
		// the stored value is the doctype's value with the keyword stripped,
		// ie `"html"` (see [`Doctype::new`])
		self.buffer.push_str("<!DOCTYPE ");
		self.buffer.push_str(doctype);
		self.buffer.push('>');
		self.write_newline();
	}

	fn visit_comment(&mut self, _cx: &VisitContext, comment: &Comment) {
		// Functional `bx`-prefixed anchors (eg `<!--bx-ref-->`) always render.
		// Authoring comments are stripped by default (the framework emits anchors
		// without a leading space, so a space-led `<!-- note -->` is authoring),
		// unless `with_comments` opted to keep them.
		if self.strip_comments && !comment.starts_with("bx") {
			return;
		}
		if let Some(nodes) = self.placed_nodes() {
			nodes.comment();
		}
		self.write_indent();
		self.buffer.push_str("<!--");
		self.buffer.push_str(comment);
		self.buffer.push_str("-->");
		self.write_newline();
	}

	fn visit_element(&mut self, cx: &VisitContext, view: ElementView) {
		let is_void = self.is_void_element(view.tag());
		if let Some(nodes) = self.placed_nodes() {
			nodes.open(cx.entity, view.tag(), is_void);
		}
		self.write_indent();
		self.buffer.push('<');
		self.buffer.push_str(view.tag());

		let is_checkbox = view.is_checkbox();
		for attr in &view.attributes {
			// the `class` attribute is merged with the `Classes` component and
			// emitted once below, so skip the raw attribute here, as is a
			// checkbox's `checked` and an input's `value` once it holds one,
			// which its state decides
			let state_decides = match attr.key() {
				"checked" => is_checkbox,
				"value" => {
					view.tag() == "input"
						&& matches!(view.value, Some(value) if !matches!(value, Value::Bool(_)))
				}
				_ => false,
			};
			if attr.key() == "class" || state_decides {
				continue;
			}
			// a null is a boolean attribute, present with no value
			let value = (!attr.value.is_null()).then(|| attr.value.to_string());
			if value.as_deref().is_some_and(|value| {
				Self::leaves_out(view.tag(), attr.key(), value)
			}) {
				continue;
			}
			self.write_attribute(attr.key(), value.as_deref());
		}

		// a control's value is markup state, never a stray text node: a
		// checkbox writes `checked` from its state, an `<input>` carries any
		// other value as its default value, a `<select>` marks the `<option>`
		// it names, and a `<textarea>` holds it as content, below. The DOM
		// sink writes the same, so the served page and the painted one agree.
		match (view.tag(), view.value) {
			("input", _) if is_checkbox => {
				if view.checked() {
					self.write_attribute("checked", None);
				}
			}
			("input", Some(value)) if !matches!(value, Value::Bool(_)) => {
				self.write_attribute("value", Some(&value.to_string()));
			}
			("select", value) => {
				self.select_value = value.map(ToString::to_string);
			}
			("option", _)
				if self.select_value.as_deref()
					== Some(view.option_value().as_str()) =>
			{
				self.write_attribute("selected", None);
			}
			_ => {}
		}

		// the `Classes` component merged with any `class` attribute into one
		// deterministic `class="…"`, so widget-emitted semantic classes reach the
		// rendered HTML (and the stylesheet that targets them), and last the
		// class the sheet declares the element's own style under
		if let Some(class) = InlineTokens::class_attribute(
			view.class_attribute(),
			self.inline_classes.get(&cx.entity),
		) {
			self.write_attribute("class", Some(&class));
		}

		#[cfg(feature = "style")]
		if view.attribute(KeyShortcuts::ATTRIBUTE).is_none()
			&& let Some(keys) = self.key_shortcuts.get(&cx.entity).cloned()
		{
			self.write_attribute(KeyShortcuts::ATTRIBUTE, Some(&keys));
		}
		#[cfg(all(feature = "style", feature = "serde"))]
		if let Some(keys) = self.key_intents.get(&cx.entity).cloned() {
			self.write_attribute(KeyIntents::ATTRIBUTE, Some(&keys));
		}

		let is_raw = self.is_raw_text_element(view.tag());

		if is_void {
			self.buffer.push_str(" />");
		} else {
			self.buffer.push('>');
		}

		if is_raw {
			self.in_raw_text_element = true;
		}
		if let Some(script) = self.vouched_scripts.get(&cx.entity) {
			self.written_scripts.push(script.clone());
			self.in_vouched_script = true;
		}

		if self.is_pretty() {
			self.buffer.push('\n');
			// a void element has no close to step back out at
			if !is_void {
				self.current_depth += 1;
			}
		}

		if let ("textarea", Some(value)) = (view.tag(), view.value) {
			self.visit_value(cx, value);
		}
	}

	fn leave_element(&mut self, cx: &VisitContext, element: &Element) {
		let is_void = self.is_void_element(element.tag());
		if is_void {
			return;
		}

		if self.is_raw_text_element(element.tag()) {
			self.in_raw_text_element = false;
		}
		if element.tag() == "select" {
			self.select_value = None;
		}

		if self.is_pretty() {
			self.current_depth = self.current_depth.saturating_sub(1);
			self.write_indent();
		}

		let written = self.buffer.len();
		if let Some(nodes) = self.placed_nodes() {
			nodes.close(written);
		}
		self.buffer.push_str("</");
		self.buffer.push_str(element.tag());
		self.buffer.push('>');
		if self.vouched_scripts.contains_key(&cx.entity) {
			self.in_vouched_script = false;
		}
		self.write_newline();
	}

	fn visit_value(&mut self, cx: &VisitContext, value: &Value) {
		if self.is_pretty() {
			self.write_indent();
		}
		let raw = value.to_string();
		if let Some(nodes) = self.placed_nodes() {
			nodes.text(cx.entity, &raw);
		}
		if self.escape_html && !self.in_raw_text_element {
			self.buffer.push_str(&html_ext::escape_text(&raw));
		} else {
			self.buffer.push_str(&raw);
		}
		if self.is_pretty() {
			self.buffer.push('\n');
		}
	}
}

impl DocRenderer for HtmlRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Html] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		cx.check_accepts(&[MediaType::Html])?;
		self.inline_classes = InlineTokens::classes(cx.world);
		#[cfg(feature = "style")]
		{
			self.key_shortcuts = KeyShortcuts::of_world(cx.world);
		}
		#[cfg(all(feature = "style", feature = "serde"))]
		{
			self.key_intents = KeyIntents::of_world(cx.world);
		}
		self.nodes = cx
			.world
			.query::<&ThinPage>()
			.iter(cx.world)
			.next()
			.map(|_| default());
		self.vouched_scripts = cx
			.world
			.query::<(Entity, &Element, &VouchedScript)>()
			.iter(cx.world)
			.filter(|(_, element, _)| element.tag() == "script")
			.map(|(entity, _, script)| (entity, script.clone()))
			.collect();
		cx.walk(self);
		let mut vouched = VouchedScripts::default();
		for script in core::mem::take(&mut self.written_scripts) {
			script.vouch(&mut vouched)?;
		}
		self.write_thin_page(cx.world, &mut vouched)?;
		cx.entity_mut().insert(vouched);
		MediaBytes::new_string(
			MediaType::Html,
			core::mem::take(&mut self.buffer),
		)
		.xok()
	}
}

impl Installer for HtmlRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_net::prelude::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;

	/// Render the tree at `root` with `renderer`, answering a default request.
	fn render_with(
		world: &mut World,
		root: Entity,
		mut renderer: HtmlRenderer,
	) -> String {
		renderer
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	#[cfg(feature = "scene")]
	/// Parse HTML (via the BSX parser's HTML mode) into a world, returning the
	/// root entity ready to render.
	fn parse_html(html: &str) -> (World, Entity) {
		let mut world = world_ext::ui_world();
		let entity = world.spawn_empty().id();
		let bytes = MediaBytes::new_html(html);
		ParseContext::new(&mut world.entity_mut(entity), &bytes)
			.parse()
			.unwrap();
		(world, entity)
	}

	#[cfg(feature = "scene")]
	/// Parse HTML then render it back with the given renderer.
	fn roundtrip_with(html: &str, renderer: HtmlRenderer) -> String {
		let (mut world, entity) = parse_html(html);
		render_with(&mut world, entity, renderer)
	}

	#[cfg(feature = "scene")]
	/// Parse HTML then render it back.
	fn roundtrip(html: &str) -> String {
		roundtrip_with(html, HtmlRenderer::new())
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_simple_element() {
		roundtrip("<div>hello</div>").xpect_eq("<div>hello</div>".to_string());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_nested_elements() {
		roundtrip("<div><span>inner</span></div>")
			.xpect_eq("<div><span>inner</span></div>".to_string());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_void_element() {
		roundtrip("<div><br>text</div>")
			.xpect_eq("<div><br />text</div>".to_string());
	}

	/// A void element, having no close tag, leaves its siblings at its own
	/// depth.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn pretty_void_element_keeps_its_depth() {
		roundtrip_with(
			"<div><hr><p>after</p></div>",
			HtmlRenderer::new().pretty(),
		)
		.xpect_eq("<div>\n\t<hr />\n\t<p>\n\t\tafter\n\t</p>\n</div>\n");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn strips_plain_comment() {
		// authoring comments are stripped so they never leak into rendered HTML
		roundtrip("<!-- hello -->").xpect_eq(String::new());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn keeps_bx_comment() {
		// functional `bx`-prefixed anchors survive
		roundtrip("<!--bx-ref-->").xpect_eq("<!--bx-ref-->".to_string());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_doctype() {
		roundtrip("<!DOCTYPE html>").xpect_eq("<!DOCTYPE html>".to_string());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_text_only() {
		roundtrip("hello world").xpect_eq("hello world".to_string());
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_attributes() {
		roundtrip("<div class=\"foo\" id=\"bar\"></div>")
			.xpect_contains("class=\"foo\"")
			.xpect_contains("id=\"bar\"");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_self_closing() {
		roundtrip("<img src=\"foo.png\" />")
			.xpect_contains("<img")
			.xpect_contains("/>");
	}

	#[beet_core::test]
	fn renders_classes_component_as_class_attribute() {
		// the `Classes` component (no `class` attribute) reaches the HTML output,
		// sorted and merged so the stylesheet's selectors match
		let mut world = World::new();
		let root = world
			.spawn((Element::new("button"), Classes::new(["btn-error", "btn"])))
			.id();
		render_with(&mut world, root, HtmlRenderer::new())
			.xpect_contains("class=\"btn btn-error\"");
	}

	/// A control's own value is markup state, never a stray text node after
	/// the tag: an `<input>`'s default value, a `<select>`'s marked option, a
	/// `<textarea>`'s content, and a checkbox's `checked`, which its value
	/// decides over the authored attribute.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn a_control_value_is_markup() {
		let mut world = world_ext::ui_world();
		let root = world
			.spawn_template(rsx! {
				<div>
					<input type="text" {Value::str("typed")}/>
					<input type="checkbox" {Value::Bool(true)}/>
					<input type="checkbox" checked {Value::Bool(false)}/>
					<input type="checkbox" checked/>
					<textarea {Value::str("lines")}/>
					<select {Value::str("b")}>
						<option value="a">"A"</option>
						<option value="b">"B"</option>
					</select>
				</div>
			})
			.unwrap()
			.id();
		render_with(&mut world, root, HtmlRenderer::new())
			.xpect_contains("<input type=\"text\" value=\"typed\" />")
			.xpect_contains(
				"<input type=\"checkbox\" checked /><input type=\"checkbox\" /><input type=\"checkbox\" checked />",
			)
			.xpect_contains("<textarea>lines</textarea>")
			.xpect_contains("<option value=\"b\" selected>B</option>")
			.xnot()
			.xpect_contains("<option value=\"a\" selected>");
	}

	#[beet_core::test]
	fn escape_text_content() {
		// The HTML parser stores text verbatim (no entity decoding),
		// so we manually build an entity tree with a raw `&` in the
		// Value to verify the renderer escapes it.
		let mut world = World::new();
		let root = world.spawn(Element::new("p")).id();
		let text = world.spawn(Value::new("a & b")).id();
		world.entity_mut(root).add_children(&[text]);

		render_with(&mut world, root, HtmlRenderer::new().with_escape_html())
			.xpect_contains("a &amp; b");
	}

	#[beet_core::test]
	fn no_escape_script_content() {
		// Text inside <script> should not be HTML-escaped.
		let mut world = World::new();
		let root = world.spawn(Element::new("script")).id();
		let text = world.spawn(Value::new("let x = 1 < 2;")).id();
		world.entity_mut(root).add_children(&[text]);

		render_with(&mut world, root, HtmlRenderer::new().with_escape_html())
			.xpect_contains("let x = 1 < 2;")
			.xnot()
			.xpect_contains("&lt;");
	}

	#[beet_core::test]
	fn no_escape_style_content() {
		// Text inside <style> should not be HTML-escaped.
		let mut world = World::new();
		let root = world.spawn(Element::new("style")).id();
		let text = world
			.spawn(Value::new("body { font-family: 'a' & 'b'; }"))
			.id();
		world.entity_mut(root).add_children(&[text]);

		render_with(&mut world, root, HtmlRenderer::new().with_escape_html())
			.xpect_contains("body { font-family: 'a' & 'b'; }")
			.xnot()
			.xpect_contains("&amp;");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn roundtrip_script_raw_text() {
		// Parsing and re-rendering script content should preserve raw text.
		roundtrip("<script>let x = 1 < 2;</script>")
			.xpect_eq("<script>let x = 1 < 2;</script>".to_string());
	}

	#[beet_core::test]
	fn escape_attribute_value() {
		// Manually build an element with a raw `&` in an attribute
		// value to verify the renderer escapes it in attribute context.
		// Attributes use the `AttributeOf` relationship.
		let mut world = World::new();
		let root = world.spawn(Element::new("a")).id();
		let text = world.spawn(Value::new("link")).id();
		world.entity_mut(root).add_children(&[text]);
		// Spawn attribute with raw ampersand via the relationship.
		world.spawn((
			Attribute::new("href"),
			Value::new("a&b"),
			AttributeOf::new(root),
		));

		render_with(&mut world, root, HtmlRenderer::new().with_escape_html())
			.xpect_contains("href=\"a&amp;b\"");
	}

	/// Each spelling of an address that runs a script.
	const SCRIPTS: &[&str] = &[
		"javascript:run()",
		"JavaScript:run()",
		" java\tscript:run()",
	];

	/// A script beet wrote is vouched for as it was written, pretty or not, so a
	/// text changed since is none the page's policy runs.
	#[beet_core::test]
	fn vouches_for_what_was_written() {
		let mut vouched = VouchedScripts::default();
		vouched.vouch("run()").unwrap();
		let render = |text: &str, renderer: HtmlRenderer| {
			let mut world = World::new();
			let root = world
				.spawn((
					Element::new("script"),
					VouchedScript::new("run()"),
					children![Value::new(text)],
				))
				.id();
			let html = render_with(&mut world, root, renderer);
			(html, world.get::<VouchedScripts>(root).cloned().unwrap())
		};
		for renderer in [HtmlRenderer::new(), HtmlRenderer::new().pretty()] {
			let (html, scripts) = render("run()", renderer);
			html.xpect_contains("<script>run()</script>");
			scripts.xpect_eq(vouched.clone());
		}
		let (html, scripts) = render("steal()", HtmlRenderer::new());
		html.xpect_contains("steal()");
		scripts.xpect_eq(vouched);
	}

	/// An address that would run a script is left out of whatever follows or
	/// frames it, however it is spelled, and one to a page is written.
	#[beet_core::test]
	fn an_address_that_runs_a_script_is_left_out() {
		let render = |tag: &str, name: &str, value: &str| {
			let mut world = World::new();
			let root = world.spawn(Element::new(tag)).id();
			ElementWorldMut::new(world.entity_mut(root))
				.set_attribute(name.to_string(), value);
			render_with(&mut world, root, HtmlRenderer::new())
		};
		for (tag, name) in [
			("a", "href"),
			("a", "HREF"),
			("a", "xlink:href"),
			("iframe", "src"),
			("form", "action"),
			("button", "formaction"),
			("object", "data"),
		] {
			for script in SCRIPTS {
				render(tag, name, script).xpect_eq(format!("<{tag}></{tag}>"));
			}
			render(tag, name, "https://example.com/beets")
				.xpect_contains("=\"https://example.com/beets\"");
		}
		// a handler and a frame's own document are scripts whatever they hold
		for (tag, name) in [
			("button", "onclick"),
			("svg", "ONLOAD"),
			("iframe", "srcdoc"),
		] {
			render(tag, name, "run()").xpect_eq(format!("<{tag}></{tag}>"));
		}
		// a character reference is written as it stands, so spells no scheme
		render("a", "href", "javascript&#58;run()")
			.xpect_eq("<a href=\"javascript&amp;#58;run()\"></a>");
		// words are no address
		render("a", "title", "javascript: the good parts")
			.xpect_contains("the good parts");
	}

	/// A record's value is an address only where it goes somewhere: a link and
	/// a frame bound to one that runs a script show without it.
	#[beet_core::test]
	fn a_record_names_no_script() {
		for script in SCRIPTS {
			let mut world =
				(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin).into_world();
			let root = world
				.spawn_template(rsx! {
					<main><a href="">"their site"</a><iframe src=""></iframe><a rel="">"a page"</a></main>
				})
				.unwrap()
				.id();
			world.entity_mut(root).insert(Record::inline(value!({
				"site": (*script),
				"clip": (*script),
				"page": "https://example.com/beets"
			})));
			let attributes = world
				.query::<(Entity, &Attribute)>()
				.iter(&world)
				.map(|(entity, name)| (entity, name.to_string()))
				.collect::<Vec<_>>();
			for (entity, name) in attributes {
				let field = match name.as_str() {
					"href" => "site",
					"src" => "clip",
					_ => "page",
				};
				world.entity_mut(entity).insert(FieldRef::new(field));
				if field == "page" {
					world.entity_mut(entity).insert(Attribute::new("href"));
				}
			}
			world.update_local();
			render_with(&mut world, root, HtmlRenderer::new()).xpect_eq(
				"<main><a>their site</a><iframe></iframe>\
				 <a href=\"https://example.com/beets\">a page</a></main>",
			);
		}
	}
}
