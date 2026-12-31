//! [`DomRenderer`]: the visitor that paints a tree into the document and
//! binds every entity to what it painted, adopting a served page where it
//! already agrees.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::query::QueryState;
use bevy::ecs::system::SystemState;
use wasm_bindgen::JsCast;

/// The namespace an html element is created in, which needs no naming.
const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MATHML_NAMESPACE: &str = "http://www.w3.org/1998/Math/MathML";

/// Paints an entity tree into a DOM element: the browser's [`HtmlRenderer`],
/// one walk creating the node each entity paints as and binding it through
/// [`DomNode`].
///
/// The target stands in for the page's `<body>`: a `<body>` in the tree binds
/// to it rather than creating one, an `<html>` is transparent, and `<head>`,
/// `<script>` and `<style>` are skipped, since the head is the served page's
/// and a script has already run. Everything else is created as the string
/// sink would write it: an element with its attributes in order and its
/// merged `class`, a control with its value, a text node, a functional `bx`
/// comment. The two sinks agree byte for byte, which the parity probe pins.
///
/// A mount ([`Self::mount`]) adopts rather than repaints: the walk and the
/// target's served children advance in lockstep, a served node the world
/// agrees with is bound as it stands (its listeners, its focus and its typed
/// value intact) and one the world disagrees with is replaced in place by a
/// fresh paint. The [`Adoption`] it returns is the conformance measure: a
/// served page and the world that rendered it adopt with nothing replaced.
///
/// A [`ForeignChildren`] element is adopted whole, never walked inside, its
/// children being the document's; painted fresh, it paints the world's
/// children, and whatever fills it in the document (a server island's
/// script, watching for inserted nodes) finds it as it lands.
pub struct DomRenderer {
	target: web_sys::Element,
}

/// What a mount found: the served nodes it bound as they stood, the nodes it
/// created or removed because the served page disagreed with the world, and
/// the adopted nodes whose text or attributes it had to set.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Adoption {
	/// Served nodes bound in place.
	pub adopted: usize,
	/// Nodes created or removed because the served page disagreed.
	pub replaced: usize,
	/// Adopted nodes whose text or attributes differed and were set.
	pub patched: usize,
}

impl Adoption {
	/// Whether the served page and the world agreed on every node.
	pub fn is_clean(&self) -> bool { self.replaced == 0 && self.patched == 0 }
}

impl core::fmt::Display for Adoption {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			f,
			"{} adopted, {} replaced, {} patched",
			self.adopted, self.replaced, self.patched
		)
	}
}

impl DomRenderer {
	/// A renderer painting into `target`.
	pub fn new(target: web_sys::Element) -> Self { Self { target } }

	/// Paint `root`'s tree into `target`, adopting the children it already
	/// shows where they agree with the world and replacing the rest in place,
	/// and bind `root` to the target when it painted no node of its own, so a
	/// change under it reconciles against the target. An empty target is a
	/// plain first paint.
	pub fn mount(
		world: &mut World,
		root: Entity,
		target: web_sys::Element,
	) -> Adoption {
		let mut renderer = Self::new(target);
		let frame = Frame::adopting(&renderer.target);
		let (_, adoption) = renderer.walk(world, root, frame);
		if !world.entity(root).contains::<DomNode>() {
			world
				.entity_mut(root)
				.insert(DomNode::document(renderer.target));
		}
		adoption
	}

	/// Paint `entity`'s subtree as fresh nodes, each bound to its entity,
	/// returning the top-level ones for the caller to place. A subtree
	/// already bound is reused, node and all, rather than painted again. The
	/// page's sheet was written without it, so the incremental pass sets its
	/// [`InlineTokens`] on its elements ([`UnstyledNode`]).
	pub fn render(
		&mut self,
		world: &mut World,
		entity: Entity,
	) -> Vec<web_sys::Node> {
		self.walk(world, entity, Frame::fresh()).0
	}

	/// One walk from `entity` under `frame`: the top-level nodes it produced
	/// and what it adopted, its bindings and the edits it found landed once
	/// the walk releases the world.
	fn walk(
		&mut self,
		world: &mut World,
		entity: Entity,
		frame: Frame,
	) -> (Vec<web_sys::Node>, Adoption) {
		#[cfg(feature = "style")]
		let is_mount = frame.adopting;
		let bound = world.query::<&DomNode>();
		let inline_classes = InlineTokens::classes(world);
		#[cfg(feature = "style")]
		let key_shortcuts = KeyShortcuts::of_world(world);
		let links = world
			.with_state::<LinkQuery, _>(|links| links.resolved_hrefs(entity));
		let mut walker = SystemState::<NodeWalker>::new(world);
		let mut painter = DomPainter::new(&self.target, world, &bound, frame);
		painter.inline_classes = inline_classes;
		painter.links = links;
		#[cfg(feature = "style")]
		{
			painter.key_shortcuts = key_shortcuts;
		}
		walker
			.get(world)
			.expect("infallible node query")
			.walk(&mut painter, entity);
		let Painted {
			roots,
			bindings,
			edits,
			adoption,
		} = painter.finish();
		for (entity, binding) in bindings {
			let mut entity = world.entity_mut(entity);
			entity.insert(binding);
			#[cfg(feature = "style")]
			if !is_mount && entity.contains::<InlineTokens>() {
				entity.insert(UnstyledNode);
			}
		}
		// a control the user edited before the world existed: the world takes
		// its value, as it takes every later `input`
		for (entity, live) in edits {
			live.write(world, entity);
		}
		(roots, adoption)
	}

	/// Whether `element` shows `tag` in the namespace it stands in.
	pub(super) fn shows_tag(element: &web_sys::Element, tag: &str) -> bool {
		let namespace = element
			.namespace_uri()
			.filter(|namespace| namespace != XHTML_NAMESPACE);
		DomPainter::element_matches(element, tag, namespace.as_deref())
	}

	/// Tags the DOM sink never paints: a script has already run, a style is
	/// baked into the head, and the head is the served page's, an element of
	/// it [bound in place](DomPainter::bind_head) at most.
	pub(super) fn is_skipped(tag: &str) -> bool {
		matches!(tag, "head" | "script" | "style")
	}

	/// The text a value paints as: a null is empty, for a boolean attribute
	/// (present and bare) as for a control (nothing typed).
	pub(super) fn text_of(value: &Value) -> String {
		match value {
			Value::Null => String::new(),
			value => value.to_string(),
		}
	}

	/// Set a control's live value, skipped when the control already holds it
	/// so a focused control is never reassigned under its caret: `checked`
	/// for a boolean, `value` otherwise.
	pub(super) fn set_control_value(node: &web_sys::Node, value: &Value) {
		if let Some(input) = node.dyn_ref::<web_sys::HtmlInputElement>() {
			match value {
				Value::Bool(checked) => {
					if input.checked() != *checked {
						input.set_checked(*checked);
					}
				}
				value => {
					let text = Self::text_of(value);
					if input.value() != text {
						input.set_value(&text);
					}
				}
			}
		} else if let Some(area) =
			node.dyn_ref::<web_sys::HtmlTextAreaElement>()
		{
			let text = Self::text_of(value);
			if area.value() != text {
				area.set_value(&text);
			}
		} else if let Some(select) =
			node.dyn_ref::<web_sys::HtmlSelectElement>()
		{
			let text = Self::text_of(value);
			if select.value() != text {
				select.set_value(&text);
			}
		}
	}
}

/// Where one open element's children land: the element they are placed in
/// and, when it adopts, the served child the next one is expected to match.
struct Frame {
	/// The element children are placed in; `None` at the top of a fresh
	/// render, where they are collected as roots.
	parent: Option<web_sys::Element>,
	/// The served node the next child is matched against, advanced as each
	/// is adopted or replaced; `None` past the last, where a child is
	/// appended. Always `None` on a frame painting fresh.
	cursor: Option<web_sys::Node>,
	/// Whether the frame adopts the element's served children, or paints
	/// fresh into an element that has none.
	adopting: bool,
}

impl Frame {
	/// The top of a fresh render: children are roots.
	fn fresh() -> Self {
		Self {
			parent: None,
			cursor: None,
			adopting: false,
		}
	}

	/// Painting into a freshly created `element`.
	fn painting(element: web_sys::Element) -> Self {
		Self {
			parent: Some(element),
			cursor: None,
			adopting: false,
		}
	}

	/// Adopting `element`'s served children, from the first.
	fn adopting(element: &web_sys::Element) -> Self {
		Self {
			parent: Some(element.clone()),
			cursor: element.first_child(),
			adopting: true,
		}
	}
}

/// What one walk produced, handed back once it releases the world.
struct Painted {
	/// The top-level nodes, in order.
	roots: Vec<web_sys::Node>,
	/// The bindings the walk made.
	bindings: Vec<(Entity, DomNode)>,
	/// Controls the served page holds an edit in, with the value to write.
	edits: Vec<(Entity, LiveValue)>,
	adoption: Adoption,
}

/// The visitor of one [`DomRenderer`] walk: what it painted, adopted and
/// bound.
struct DomPainter<'w> {
	target: &'w web_sys::Element,
	document: web_sys::Document,
	world: &'w World,
	/// The bindings made before this walk, so a bound subtree is reused.
	bound: &'w QueryState<&'static DomNode>,
	/// The frames being painted into, innermost last; the root frame is the
	/// walk's own and is closed by [`Self::finish`].
	frames: Vec<Frame>,
	/// The top-level nodes the walk produced, in order.
	roots: Vec<web_sys::Node>,
	/// The bindings the walk made, applied once it holds the world again.
	bindings: Vec<(Entity, DomNode)>,
	/// Adopted controls holding an edit made before the world existed.
	edits: Vec<(Entity, LiveValue)>,
	adoption: Adoption,
	/// The value of the `<select>` being painted fresh, for the `<option>`
	/// it names; an adopted select's served options already carry theirs.
	select_value: Option<String>,
	/// Whether the walk is within the `<head>`.
	in_head: bool,
	/// The class each element carrying an [`InlineTokens`] wears, as the
	/// string sink writes it.
	inline_classes: HashMap<Entity, ClassName>,
	/// The `href` of each link whose page is not the document's, as
	/// [`FollowsLinks`] resolves it.
	links: HashMap<Entity, String>,
	/// The keys each element's claim means, as the string sink writes them.
	#[cfg(feature = "style")]
	key_shortcuts: HashMap<Entity, String>,
}

impl<'w> DomPainter<'w> {
	fn new(
		target: &'w web_sys::Element,
		world: &'w World,
		bound: &'w QueryState<&'static DomNode>,
		frame: Frame,
	) -> Self {
		Self {
			target,
			document: target
				.owner_document()
				.unwrap_or_else(document_ext::document),
			world,
			bound,
			frames: vec![frame],
			roots: default(),
			bindings: default(),
			edits: default(),
			adoption: default(),
			select_value: None,
			in_head: false,
			inline_classes: default(),
			links: default(),
			#[cfg(feature = "style")]
			key_shortcuts: default(),
		}
	}

	/// Close the root frame and hand back what the walk produced.
	fn finish(mut self) -> Painted {
		if let Some(frame) = self.frames.pop() {
			self.close(frame);
		}
		Painted {
			roots: self.roots,
			bindings: self.bindings,
			edits: self.edits,
			adoption: self.adoption,
		}
	}

	/// Place `node` where the walk stands: before the served node the frame
	/// expects next, at the end of the element being painted into, or as a
	/// root.
	fn place(&mut self, node: &web_sys::Node) {
		match self.frames.last() {
			Some(Frame {
				parent: Some(parent),
				cursor,
				..
			}) => {
				parent.insert_before(node, cursor.as_ref()).ok();
			}
			_ => self.roots.push(node.clone()),
		}
	}

	/// The served node at the cursor when `matches` accepts it, taken and
	/// counted as adopted; nothing otherwise, the cursor untouched.
	fn take_if(
		&mut self,
		matches: impl FnOnce(&web_sys::Node) -> bool,
	) -> Option<web_sys::Node> {
		let frame = self.frames.last_mut().filter(|frame| frame.adopting)?;
		let node = frame.cursor.clone().filter(|node| matches(node))?;
		frame.cursor = node.next_sibling();
		self.adoption.adopted += 1;
		Some(node)
	}

	/// The served node at the cursor when `matches` accepts it, else a
	/// mismatch: the served node in that place (if any) is removed and
	/// counted as replaced, so the caller's fresh paint lands where it stood.
	/// `painting` names what the world paints there, for the mismatch's log.
	fn adopt(
		&mut self,
		painting: &str,
		matches: impl FnOnce(&web_sys::Node) -> bool,
	) -> Option<web_sys::Node> {
		if !self.frames.last().is_some_and(|frame| frame.adopting) {
			return None;
		}
		if let Some(node) = self.take_if(matches) {
			return Some(node);
		}
		let frame = self.frames.last_mut().expect("an adopting frame");
		let served = frame.cursor.take();
		frame.cursor = served.as_ref().and_then(web_sys::Node::next_sibling);
		if let Some(node) = &served
			&& let Some(parent) = node.parent_node()
		{
			parent.remove_child(node).ok();
		}
		let within = frame
			.parent
			.as_ref()
			.map(|parent| {
				format!(
					"<{} class={:?}>",
					parent.tag_name(),
					// never `class_name`, no string on an svg element
					parent.get_attribute("class").unwrap_or_default()
				)
			})
			.unwrap_or_else(|| "the page's roots".into());
		debug!(
			"adoption replaced a served {:?} with {painting} in {within}",
			served.map(|node| node.node_name())
		);
		self.adoption.replaced += 1;
		None
	}

	/// Close `frame`: whatever served children it never reached are the
	/// page's surplus, removed and counted.
	fn close(&mut self, frame: Frame) {
		let Frame {
			parent: Some(parent),
			mut cursor,
			adopting: true,
		} = frame
		else {
			return;
		};
		while let Some(node) = cursor {
			cursor = node.next_sibling();
			debug!("adoption removed a surplus {:?}", node.node_name());
			parent.remove_child(&node).ok();
			self.adoption.replaced += 1;
		}
	}

	/// Bind `entity` to the node it painted as, stamped so the node answers
	/// for it.
	fn bind(&mut self, entity: Entity, binding: DomNode) {
		DomNode::stamp(binding.get(), entity);
		self.bindings.push((entity, binding));
	}

	/// The namespace `tag` is created in: its own for an `<svg>` or `<math>`
	/// root, else its parent's unless that is html, which needs no naming.
	fn namespace_for(&self, tag: &str) -> Option<String> {
		let parent = self
			.frames
			.iter()
			.rev()
			.find_map(|frame| frame.parent.as_ref())
			.unwrap_or(self.target);
		match tag {
			"svg" => Some(SVG_NAMESPACE.into()),
			"math" => Some(MATHML_NAMESPACE.into()),
			_ => parent
				.namespace_uri()
				.filter(|namespace| namespace != XHTML_NAMESPACE),
		}
	}

	/// The element `tag` creates in `namespace`; an unusable tag paints as a
	/// `<span>` and says so.
	fn create_element(
		&self,
		tag: &str,
		namespace: Option<&str>,
	) -> web_sys::Element {
		let created = match namespace {
			Some(namespace) => {
				self.document.create_element_ns(Some(namespace), tag)
			}
			None => self.document.create_element(tag),
		};
		created.unwrap_or_else(|err| {
			error!("`<{tag}>` cannot be created, painting a span: {err:?}");
			self.document
				.create_element("span")
				.expect("a span always creates")
		})
	}

	/// Whether a served element is the one `tag` would create: the same
	/// name (html is case-insensitive, other namespaces are not) in the
	/// same namespace.
	fn element_matches(
		element: &web_sys::Element,
		tag: &str,
		namespace: Option<&str>,
	) -> bool {
		let served = element.namespace_uri();
		let html = served.as_deref().is_none_or(|ns| ns == XHTML_NAMESPACE);
		let same_namespace = match namespace {
			Some(namespace) => served.as_deref() == Some(namespace),
			None => html,
		};
		same_namespace
			&& match html {
				true => element.tag_name().eq_ignore_ascii_case(tag),
				false => element.tag_name() == tag,
			}
	}

	/// Set the element's attributes as the string sink writes them, in
	/// order and without what it leaves out, binding each attribute entity to
	/// the element it sets; the
	/// merged `class` follows the control's value, see [`Self::apply_class`].
	fn apply_attributes(
		&mut self,
		entity: Entity,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		let is_checkbox = view.is_checkbox();
		for attr in &view.attributes {
			// a checkbox's `checked` is its state's, see `apply_value`
			if attr.key() == "class" || (is_checkbox && attr.key() == "checked")
			{
				continue;
			}
			if let Some(text) = self.attribute_text(entity, view.tag(), attr) {
				element.set_attribute(attr.key(), &text).ok();
			}
		}
		self.bind_attributes(element, view);
	}

	/// What `attribute` of `entity`, a `tag`, says in the document, `None`
	/// where it is left out ([`HtmlRenderer::leaves_out`]).
	fn attribute_text(
		&self,
		entity: Entity,
		tag: &str,
		attribute: &AttributeView,
	) -> Option<String> {
		self.links
			.get(&entity)
			.filter(|_| attribute.key() == "href")
			.cloned()
			.unwrap_or_else(|| DomRenderer::text_of(attribute.value))
			.xsome()
			.filter(|text| {
				!HtmlRenderer::leaves_out(tag, attribute.key(), text)
			})
	}

	/// Bind each attribute entity to the element it sets.
	fn bind_attributes(
		&mut self,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		for attr in &view.attributes {
			self.bindings
				.push((attr.entity, DomNode::attribute(element.clone())));
		}
	}

	/// The merged `class`, last as the string sink writes it, so the two
	/// serialize their attributes in one order.
	fn apply_class(
		&self,
		entity: Entity,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		if let Some(class) = self.class_of(entity, view) {
			element.set_attribute("class", &class).ok();
		}
	}

	/// The keys `entity`'s claim means, unless its author wrote their own.
	#[cfg(feature = "style")]
	fn apply_key_shortcuts(
		&self,
		entity: Entity,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		if view.attribute(KeyShortcuts::ATTRIBUTE).is_none()
			&& let Some(keys) = self.key_shortcuts.get(&entity)
		{
			element.set_attribute(KeyShortcuts::ATTRIBUTE, keys).ok();
		}
	}

	/// `entity`'s `class` attribute as the string sink writes it, its inline
	/// style's class last.
	fn class_of(&self, entity: Entity, view: &ElementView) -> Option<String> {
		InlineTokens::class_attribute(
			view.class_attribute(),
			self.inline_classes.get(&entity),
		)
	}

	/// A control's value in markup, as the string sink writes it (see
	/// [`HtmlRenderer`]), so the served page and the painted one agree: an
	/// `<input>`'s default value, a `<select>`'s marked option, a
	/// `<textarea>`'s content.
	fn apply_value(&mut self, element: &web_sys::Element, view: &ElementView) {
		match (view.tag(), view.value) {
			("input", _) if view.is_checkbox() => {
				if view.checked() {
					element.set_attribute("checked", "").ok();
				}
			}
			("input", Some(value)) if !matches!(value, Value::Bool(_)) => {
				element.set_attribute("value", &value.to_string()).ok();
			}
			("textarea", Some(value)) => {
				element.set_text_content(Some(&value.to_string()));
			}
			("select", value) => {
				self.select_value = value.map(ToString::to_string);
			}
			("option", _)
				if self.select_value.as_deref()
					== Some(view.option_value().as_str()) =>
			{
				element.set_attribute("selected", "").ok();
			}
			_ => {}
		}
	}

	/// An adopted element's attributes: only what the world states is
	/// touched, each set when the served element disagrees, and the merged
	/// `class` compared whole. Taken off are a boolean attribute the world
	/// says is absent ([`Attribute::is_absent`]) and a served `hidden` it does
	/// not state, whose presence alone hides the element. Its attribute
	/// entities bind to it either way.
	fn adopt_attributes(
		&mut self,
		entity: Entity,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		let is_checkbox = view.is_checkbox();
		for attr in &view.attributes {
			// a checkbox's `checked` is its state's, see `adopt_value`
			if attr.key() == "class" || (is_checkbox && attr.key() == "checked")
			{
				continue;
			}
			let text = self.attribute_text(entity, view.tag(), attr);
			let served = element.get_attribute(attr.key());
			if served != text {
				self.patched(
					view.tag(),
					attr.key(),
					served.as_deref(),
					text.as_deref().unwrap_or_default(),
				);
				match text {
					Some(text) => element.set_attribute(attr.key(), &text).ok(),
					None => element.remove_attribute(attr.key()).ok(),
				};
			}
		}
		for name in self.absent_attributes(entity) {
			if is_checkbox && name == "checked" {
				continue;
			}
			if let Some(served) = element.get_attribute(&name) {
				self.patched(view.tag(), &name, Some(&served), "absent");
				element.remove_attribute(&name).ok();
			}
		}
		if view.attribute("hidden").is_none()
			&& let Some(served) = element.get_attribute("hidden")
		{
			self.patched(view.tag(), "hidden", Some(&served), "shown");
			element.remove_attribute("hidden").ok();
		}
		self.bind_attributes(element, view);
		let class = self.class_of(entity, view);
		let served = element.get_attribute("class");
		if served != class {
			self.patched(
				view.tag(),
				"class",
				served.as_deref(),
				class.as_deref().unwrap_or_default(),
			);
			match class {
				Some(class) => {
					element.set_attribute("class", &class).ok();
				}
				None => {
					element.remove_attribute("class").ok();
				}
			}
		}
	}

	/// The boolean attributes the world says `entity` is without
	/// ([`Attribute::is_absent`]).
	fn absent_attributes(&self, entity: Entity) -> Vec<SmolStr> {
		self.world
			.get::<Attributes>(entity)
			.into_iter()
			.flat_map(|attributes| attributes.iter())
			.filter_map(|attribute| self.world.get_entity(attribute).ok())
			.filter_map(|attribute| {
				let name = attribute.get::<Attribute>()?;
				name.is_absent(
					attribute.get::<Value>()?,
					attribute.contains::<FieldRef>(),
				)
				.then(|| SmolStr::from(name.as_str()))
			})
			.collect()
	}

	/// Count a patch, naming it for the person tuning a page's conformance.
	fn patched(
		&mut self,
		tag: &str,
		what: &str,
		served: Option<&str>,
		world: &str,
	) {
		debug!(
			"adoption patched <{tag}> {what}: served {served:?}, world {world:?}"
		);
		self.adoption.patched += 1;
	}

	/// An adopted control's value: what the user changed before the world
	/// existed is the world's to take, and a control the served markup
	/// shows otherwise than the world, a page served before its form was
	/// filled, takes the world's, counted.
	fn adopt_value(
		&mut self,
		entity: Entity,
		element: &web_sys::Element,
		view: &ElementView,
	) {
		if let Some(live) = LiveValue::edited(element) {
			self.edits.push((entity, live));
			return;
		}
		if let Some(checked) = view.checkbox() {
			if let Some(input) = element
				.dyn_ref::<web_sys::HtmlInputElement>()
				.filter(|input| input.default_checked() != checked)
			{
				let served = input.default_checked().to_string();
				self.patched(
					view.tag(),
					"checked",
					Some(&served),
					&checked.to_string(),
				);
				input.set_default_checked(checked);
				input.set_checked(checked);
			}
			return;
		}
		let Some(value) =
			view.value.filter(|value| !matches!(value, Value::Bool(_)))
		else {
			return;
		};
		let text = DomRenderer::text_of(value);
		let served = element
			.dyn_ref::<web_sys::HtmlInputElement>()
			.map(|input| input.value())
			.or_else(|| {
				element
					.dyn_ref::<web_sys::HtmlTextAreaElement>()
					.map(|area| area.value())
			});
		if let Some(served) = served
			&& served != text
		{
			self.patched(view.tag(), "value", Some(&served), &text);
			DomRenderer::set_control_value(element, value);
		}
	}

	/// The served text node at the cursor, adopted: split where the world's
	/// text ends when adjacent text entities parsed as one node, or its data
	/// set (and counted) when it differs. An empty text, which no served
	/// page carries a node for, is created without a count.
	fn adopt_text(&mut self, text: &str) -> Option<web_sys::Node> {
		let frame = self.frames.last().filter(|frame| frame.adopting)?;
		let served = frame
			.cursor
			.as_ref()
			.and_then(|node| node.dyn_ref::<web_sys::Text>())
			.cloned();
		let Some(served) = served else {
			return match text.is_empty() {
				true => None,
				false => self.adopt(&format!("text {text:?}"), |_| false),
			};
		};
		let data = served.data();
		if data != text {
			if data.starts_with(text) {
				served.split_text(text.encode_utf16().count() as u32).ok();
			} else {
				self.patched("text", "data", Some(&data), text);
				served.set_data(text);
			}
		}
		self.take_if(|_| true)
	}

	/// Adopt the served `tag` element at the cursor as a [`ForeignChildren`]
	/// `entity`: bound with its attribute entities and never walked inside,
	/// answering whether it was, so a fresh paint (or a mismatch, replaced
	/// as any element's) walks on instead.
	fn adopt_foreign(&mut self, entity: Entity, tag: &str) -> bool {
		let namespace = self.namespace_for(tag);
		let Some(node) = self.take_if(|node| {
			node.dyn_ref::<web_sys::Element>().is_some_and(|element| {
				Self::element_matches(element, tag, namespace.as_deref())
			})
		}) else {
			return false;
		};
		let element = node.clone().unchecked_into::<web_sys::Element>();
		for attribute in self
			.world
			.get::<Attributes>(entity)
			.into_iter()
			.flat_map(|attributes| attributes.iter())
		{
			self.bindings
				.push((attribute, DomNode::attribute(element.clone())));
		}
		self.bind(entity, DomNode::node(node));
		true
	}
}

/// The document's own elements, which no page paints and each binds where an
/// attribute of it follows something.
impl DomPainter<'_> {
	/// Whether an attribute of `entity` follows anything, a record's field or a
	/// component's.
	fn has_bound_attribute(&self, entity: Entity) -> bool {
		self.world
			.get::<Attributes>(entity)
			.into_iter()
			.flat_map(|attributes| attributes.iter())
			.any(|attribute| self.is_bound_attribute(attribute))
	}

	fn is_bound_attribute(&self, attribute: Entity) -> bool {
		let attribute = self.world.entity(attribute);
		attribute.contains::<FieldRef>()
			|| attribute.contains::<UserFieldRef>()
			|| attribute.contains::<ReflectFieldRef>()
			|| attribute.contains::<ResourceFieldRef>()
	}

	/// Bind `entity` to `element` of the document, the attributes and the
	/// entity of an earlier page no longer its own.
	fn bind_document(
		&mut self,
		entity: Entity,
		element: web_sys::Element,
		view: &ElementView,
	) {
		self.adopt_attributes(entity, &element, view);
		self.bind(entity, DomNode::document(element));
	}

	/// Bind an element of the head with a bound attribute to the served one it
	/// is, the first of its tag with every other attribute it states. One the
	/// served head lacks, ie that of a page navigated to, is never painted.
	fn bind_head(&mut self, entity: Entity, view: &ElementView) {
		let stated = view
			.attributes
			.iter()
			.filter(|attribute| !self.is_bound_attribute(attribute.entity))
			.map(|attribute| {
				(attribute.key(), DomRenderer::text_of(attribute.value))
			})
			.collect::<Vec<_>>();
		let children = document_ext::head().children();
		let served = (0..children.length())
			.filter_map(|index| children.item(index))
			.find(|element| {
				DomRenderer::shows_tag(element, view.tag())
					&& stated.iter().all(|(key, text)| {
						element.get_attribute(key).as_ref() == Some(text)
					})
			});
		if let Some(element) = served {
			self.bind_document(entity, element, view);
		}
	}
}

impl NodeVisitor for DomPainter<'_> {
	fn skip_node(
		&mut self,
		cx: &VisitContext,
		(_, _, element, ..): &NodeView,
	) -> bool {
		// the head holds nothing to paint, only what may follow something
		if self.in_head {
			return element.is_some() && !self.has_bound_attribute(cx.entity);
		}
		// a subtree already painted is reused where it stands in the walk
		if let Ok(DomNode::Node(node)) =
			self.bound.get_manual(self.world, cx.entity)
		{
			let node = (**node).clone();
			if self
				.adopt("a painted subtree", |served| *served == node)
				.is_none()
			{
				self.place(&node);
			}
			return true;
		}
		// a served element whose children are the document's is adopted
		// whole; one the page lacks paints as any element
		if let Some(element) = element
			&& self.world.entity(cx.entity).contains::<ForeignChildren>()
		{
			return self.adopt_foreign(cx.entity, element.tag());
		}
		let Some(tag) = element
			.map(|element| element.tag())
			.filter(|tag| DomRenderer::is_skipped(tag))
		else {
			return false;
		};
		// the document's own, walked for what in it is bound
		if tag == "head" {
			return false;
		}
		// a skipped tag the served page carries is bound where it stands, so
		// a later reconcile keeps it; one it lacks is never painted
		if let Some(node) = self.take_if(|node| {
			node.dyn_ref::<web_sys::Element>().is_some_and(|element| {
				Self::element_matches(element, tag, None)
			})
		}) {
			self.bind(cx.entity, DomNode::node(node));
		}
		true
	}

	fn visit_comment(&mut self, cx: &VisitContext, comment: &Comment) {
		if self.in_head {
			return;
		}
		// functional `bx` anchors paint; authoring comments never reach a page
		if !comment.starts_with("bx") {
			return;
		}
		let node = match self.adopt("a comment", |node| {
			node.dyn_ref::<web_sys::Comment>().is_some()
		}) {
			Some(node) => {
				let served = node.unchecked_ref::<web_sys::Comment>();
				let data = served.data();
				if data != **comment {
					self.patched("comment", "data", Some(&data), comment);
					served.set_data(comment);
				}
				node
			}
			None => {
				let node = self.document.create_comment(comment);
				self.place(&node);
				node.into()
			}
		};
		self.bind(cx.entity, DomNode::node(node));
	}

	fn visit_element(&mut self, cx: &VisitContext, view: ElementView) {
		match view.tag() {
			_ if self.in_head => {
				return self.bind_head(cx.entity, &view);
			}
			"head" => {
				self.in_head = true;
				return;
			}
			// the document's own: transparent, and the target stands in
			"html" => {
				if self.has_bound_attribute(cx.entity)
					&& let Some(root) = self.document.document_element()
				{
					self.bind_document(cx.entity, root, &view);
				}
				return;
			}
			"body" => {
				let target = self.target.clone();
				self.adopt_attributes(cx.entity, &target, &view);
				self.bind(cx.entity, DomNode::document(target));
				return;
			}
			_ => {}
		}
		let namespace = self.namespace_for(view.tag());
		let adopted = self.adopt(&format!("<{}>", view.tag()), |node| {
			node.dyn_ref::<web_sys::Element>().is_some_and(|element| {
				Self::element_matches(element, view.tag(), namespace.as_deref())
			})
		});
		let element = match adopted {
			Some(node) => {
				let element = node.unchecked_into::<web_sys::Element>();
				// the user's edit first, since an attribute patched, ie a
				// range's `max`, may clamp it
				if view.element.displays_value()
					|| TableGrid::is_cell_tag(view.tag())
				{
					self.adopt_value(cx.entity, &element, &view);
				}
				self.adopt_attributes(cx.entity, &element, &view);
				#[cfg(feature = "style")]
				self.apply_key_shortcuts(cx.entity, &element, &view);
				// a textarea's served child is its value, never surplus
				self.frames.push(match view.tag() {
					"textarea" => Frame::painting(element.clone()),
					_ => Frame::adopting(&element),
				});
				element
			}
			None => {
				let element =
					self.create_element(view.tag(), namespace.as_deref());
				self.apply_attributes(cx.entity, &element, &view);
				self.apply_value(&element, &view);
				self.apply_class(cx.entity, &element, &view);
				#[cfg(feature = "style")]
				self.apply_key_shortcuts(cx.entity, &element, &view);
				self.place(&element);
				self.frames.push(Frame::painting(element.clone()));
				element
			}
		};
		self.bind(cx.entity, DomNode::node(element));
	}

	fn leave_element(&mut self, _cx: &VisitContext, element: &Element) {
		match element.tag() {
			"head" => self.in_head = false,
			"html" | "body" => {}
			_ if self.in_head => {}
			_ => self.leave_painted(element),
		}
	}

	fn visit_value(&mut self, cx: &VisitContext, value: &Value) {
		if self.in_head {
			return;
		}
		let text = value.to_string();
		let node = match self.adopt_text(&text) {
			Some(node) => node,
			None => {
				let node = self.document.create_text_node(&text);
				self.place(&node);
				node.into()
			}
		};
		self.bind(cx.entity, DomNode::node(node));
	}
}

impl DomPainter<'_> {
	/// Close the frame of `element`, which the walk painted or adopted.
	fn leave_painted(&mut self, element: &Element) {
		let Some(frame) = self.frames.pop() else {
			return;
		};
		let painted = frame.parent.clone().filter(|_| !frame.adopting);
		self.close(frame);
		// a fresh select's value lands once its options exist
		if element.tag() == "select"
			&& let Some(value) = self.select_value.take()
			&& let Some(select) = painted.and_then(|element| {
				element.dyn_into::<web_sys::HtmlSelectElement>().ok()
			}) {
			select.set_value(&value);
		}
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use wasm_bindgen::JsCast;

	/// The control-heavy tree the probes run over, its inline tokens named by
	/// the style system.
	fn controls_page(app: &mut App) -> Entity {
		app.install_types::<crate::style::material::MaterialStylePlugin>();
		let host = build(app, rsx! {
			<main class="page" {Classes::new(["note"])}>
				<h1 id="title">"Garden & <friends>"</h1>
				<p data-kind="note" {InlineTokens::parse("{opacity:0.5}").unwrap()}>
					"Every "<em>"entity"</em>" is a scene"
				</p>
				<TextField field={FieldRef::new("name")} placeholder="who"/>
				<Select field={FieldRef::new("bed")}>
					<option value="carrots">"Carrots"</option>
					<option value="beets">"Beets"</option>
				</Select>
				<Checkbox field={FieldRef::new("done")}/>
				<textarea {Value::str("a\nb")}/>
			</main>
		});
		set_document(
			app,
			host,
			value!({
				"name": "pete",
				"bed": "beets",
				"done": true,
			}),
		);
		// the bindings sync, then the checkbox mirrors its `checked`
		app.update();
		app.update();
		host
	}

	/// The parity probe: what the DOM sink paints serializes exactly as the
	/// string sink writes, through attributes in order, merged classes (an
	/// element's [`InlineTokens`]' among them),
	/// escaped text, a control's value, a checkbox's `checked` and a select's
	/// marked option.
	#[beet_core::test(browser)]
	fn paints_what_the_string_sink_writes() {
		let mut app = dom_app();
		let host = controls_page(&mut app);
		let target = paint(&mut app, host);
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
	}

	/// The conformance probe: the served page, parsed by the browser, adopts
	/// with nothing replaced or patched, every entity bound to the served
	/// node that stood there, and an empty target is a plain first paint.
	#[beet_core::test(browser)]
	fn adopts_the_served_page_untouched() {
		let mut app = dom_app();
		let host = controls_page(&mut app);
		let target = serve(&mut app, host);
		let served = target.query_selector("h1").unwrap().unwrap();
		let adoption = adopt(&mut app, host, &target);
		adoption.is_clean().xpect_true();
		adoption.adopted.xpect_greater_than(10);
		let heading = element(app.world_mut(), "h1");
		node_of(app.world(), heading)
			.xpect_eq(served.dyn_into::<web_sys::Node>().unwrap());
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
		// a fresh target is painted rather than adopted, and says so
		let mut app = dom_app();
		let host = controls_page(&mut app);
		let fresh = container();
		let adoption = adopt(&mut app, host, &fresh);
		adoption.adopted.xpect_eq(0);
		adoption.replaced.xpect_greater_than(0);
		fresh.inner_html().xpect_eq(ssr_html(app.world_mut(), host));
	}

	/// A served node the world disagrees with is replaced in its place and
	/// counted, a differing text or attribute is set and counted, surplus
	/// served nodes go, and the result is the world's page either way.
	#[beet_core::test(browser)]
	fn a_mismatch_is_replaced_in_place() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<ul><li id="a">"a"</li><li id="b">"b"</li></ul>
		});
		let target = container();
		target.set_inner_html(
			"<ul><li id=\"x\">a</li><p>stale</p><li id=\"c\">b</li></ul><footer></footer>",
		);
		let kept = target.query_selector("li").unwrap().unwrap();
		let adoption = adopt(&mut app, host, &target);
		// the first `<li>` adopted with its id patched, the `<p>` replaced by
		// a fresh `<li>`, the surplus `<li>` and `<footer>` removed
		adoption.replaced.xpect_eq(3);
		adoption.patched.xpect_eq(1);
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
		let first = element(app.world_mut(), "li");
		node_of(app.world(), first)
			.xpect_eq(kept.dyn_into::<web_sys::Node>().unwrap());
	}

	/// An element served hidden and shown by the time its page boots, ie who
	/// the user is signed in as, is shown.
	///
	/// REGRESSION: adoption set what the world stated and left the rest, so
	/// a served `hidden` outlived the world taking it off.
	#[beet_core::test(browser)]
	fn shows_what_was_served_hidden() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <p>"beetlover"</p> });
		let target = container();
		target.set_inner_html("<p hidden=\"\">beetlover</p>");
		adopt(&mut app, host, &target).patched.xpect_eq(1);
		target.inner_html().as_str().xpect_eq("<p>beetlover</p>");
	}

	/// A mismatch inside an `<svg>` is replaced as one in html is.
	///
	/// REGRESSION: naming the parent for the log read its `className`, on an
	/// svg element an object rather than a string, and the page trapped.
	#[beet_core::test(browser)]
	fn a_mismatch_in_an_svg_is_replaced_in_place() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<svg class="beet"><circle r="2"></circle></svg>
		});
		let target = container();
		target.set_inner_html(
			"<svg class=\"beet\"><rect width=\"2\"></rect></svg>",
		);
		adopt(&mut app, host, &target).replaced.xpect_eq(1);
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
	}

	/// A control served before its world filled it takes the world's value,
	/// counted, while one the user typed into keeps theirs for the world.
	///
	/// REGRESSION: beet.org's palette editor served its pickers empty, and
	/// the tab adopting them never wrote the colors its world held.
	#[beet_core::test(browser)]
	fn a_stale_served_control_takes_the_worlds_value() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <input type="text"/> });
		let input = element(app.world_mut(), "input");
		app.world_mut()
			.entity_mut(input)
			.insert(Value::str("garden"));
		let target = container();
		target.set_inner_html("<input type=\"text\">");
		let adoption = adopt(&mut app, host, &target);
		adoption.patched.xpect_eq(1);
		target
			.query_selector("input")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap()
			.value()
			.xpect_eq("garden");
	}

	/// A served control showing only what its type makes of no value, a
	/// color input's `#000000`, holds no edit of its user's: it takes the
	/// world's value, which stays the world's.
	///
	/// REGRESSION: beet.org's color schemes page served its pickers empty,
	/// and the tab adopting them stored every key of its user's theme as
	/// black.
	#[beet_core::test(browser)]
	fn a_served_colors_blank_is_no_edit() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <input type="color"/> });
		let input = element(app.world_mut(), "input");
		app.world_mut()
			.entity_mut(input)
			.insert(Value::str("#9c1f4a"));
		let target = container();
		target.set_inner_html("<input type=\"color\">");
		adopt(&mut app, host, &target).patched.xpect_eq(1);
		app.update();
		app.world()
			.get::<Value>(input)
			.unwrap()
			.clone()
			.xpect_eq(Value::str("#9c1f4a"));
		target
			.query_selector("input")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap()
			.value()
			.xpect_eq("#9c1f4a");
	}

	/// Adjacent text entities serve as one text node, which adoption splits
	/// where the first ends; a text the served page disagrees with is set.
	#[beet_core::test(browser)]
	fn adjacent_texts_split_the_served_node() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<p>{"Every "}{"entity"}</p>
		});
		let target = serve(&mut app, host);
		adopt(&mut app, host, &target).is_clean().xpect_true();
		let paragraph = element(app.world_mut(), "p");
		let texts: Vec<Entity> = app
			.world()
			.get::<Children>(paragraph)
			.unwrap()
			.iter()
			.collect();
		node_of(app.world(), texts[0])
			.text_content()
			.xpect_eq(Some("Every ".to_string()));
		node_of(app.world(), texts[1])
			.text_content()
			.xpect_eq(Some("entity".to_string()));
		// a stale text is patched in place
		let target = container();
		target.set_inner_html("<p>Every thing</p>");
		let served = target.query_selector("p").unwrap().unwrap().first_child();
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<p>{"Every "}{"entity"}</p>
		});
		let adoption = adopt(&mut app, host, &target);
		adoption.patched.xpect_eq(1);
		adoption.replaced.xpect_eq(0);
		let paragraph = element(app.world_mut(), "p");
		let first = app.world().get::<Children>(paragraph).unwrap()[0];
		node_of(app.world(), first).xpect_eq(served.unwrap());
		target
			.text_content()
			.xpect_eq(Some("Every entity".to_string()));
	}

	/// A control the user edited before the world existed hands its value
	/// to the world; one left as served writes nothing.
	#[beet_core::test(browser)]
	fn an_edited_control_lands_in_the_world() {
		let mut app = dom_app();
		let host = controls_page(&mut app);
		let target = serve(&mut app, host);
		let input = target
			.query_selector("input[type=text]")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		let checkbox = target
			.query_selector("input[type=checkbox]")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		let select = target
			.query_selector("select")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlSelectElement>()
			.unwrap();
		// the visitor typed, unticked and re-picked before the wasm arrived
		input.set_value("peter");
		checkbox.set_checked(false);
		select.set_value("carrots");
		adopt(&mut app, host, &target).is_clean().xpect_true();
		app.update();
		field(app.world(), host, "name").xpect_eq(Value::str("peter"));
		field(app.world(), host, "done").xpect_eq(Value::Bool(false));
		field(app.world(), host, "bed").xpect_eq(Value::str("carrots"));
		// the controls keep what they hold: nothing was reassigned
		input.value().xpect_eq("peter");
		// an untouched page writes nothing back
		let mut app = dom_app();
		let host = controls_page(&mut app);
		let target = serve(&mut app, host);
		adopt(&mut app, host, &target);
		app.update();
		field(app.world(), host, "name").xpect_eq(Value::str("pete"));
	}

	/// An edit is read before the attributes are patched: a range whose
	/// page script raised its `max` and moved it keeps its value though the
	/// world's `max` clamps the served control.
	///
	/// REGRESSION: the splash's live player opened at zero, its static form's
	/// time clamped away by the world's `max="0"` before the mount read it.
	#[beet_core::test(browser)]
	fn an_edit_is_read_before_an_attribute_clamps_it() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<input type="range" min="0" max="0" step="0.01" {Value::Float(0.)}/>
		});
		let target = serve(&mut app, host);
		let range = target
			.query_selector("input")
			.unwrap()
			.unwrap()
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		// the page's script, before the wasm arrived
		range.set_max("5");
		range.set_value("2.5");
		adopt(&mut app, host, &target);
		app.update();
		let input = element(app.world_mut(), "input");
		app.world()
			.get::<Value>(input)
			.unwrap()
			.clone()
			.xpect_eq(Value::Float(2.5));
	}

	/// An inline svg paints in its own namespace with `viewBox` in its case
	/// (a namespaced attribute is case-sensitive, and a lowercased one is
	/// ignored by the browser), matching the served page, which adopts
	/// untouched.
	#[beet_core::test(browser)]
	fn an_inline_svg_keeps_its_case() {
		let svg_page = |app: &mut App| {
			build(app, rsx! {
				<figure class="diagram">
					<svg viewBox="0 0 10 10">
						<rect width="10" height="10" fill="var(--diagram-node-fill)"/>
					</svg>
				</figure>
			})
		};
		let mut app = dom_app();
		let host = svg_page(&mut app);
		let target = paint(&mut app, host);
		let svg = target.query_selector("svg").unwrap().unwrap();
		svg.namespace_uri()
			.xpect_eq(Some("http://www.w3.org/2000/svg".to_string()));
		svg.get_attribute("viewBox")
			.xpect_eq(Some("0 0 10 10".to_string()));
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
		// the served picture adopts untouched
		let mut app = dom_app();
		let host = svg_page(&mut app);
		let served = serve(&mut app, host);
		adopt(&mut app, host, &served).is_clean().xpect_true();
	}

	/// The conformance probe over prose: a markdown page with a table, a
	/// fenced block and inline code, the shapes a browser's parser is most
	/// tempted to reshape, adopts untouched.
	#[cfg(feature = "markdown")]
	#[beet_core::test(browser)]
	fn a_markdown_page_adopts_untouched() {
		use beet_scene::prelude::ParseContext;
		let mut app = dom_app();
		let host = app.world_mut().spawn_empty().id();
		let markdown = MediaBytes::new_markdown(
			"# Routing\n\n`<RoutesFolder/>` scans:\n\n| file | route |\n| --- | --- |\n| `a.md` | `/a` |\n| `b/c.md` | `/b/c` |\n\nFrontmatter:\n\n```toml\n+++\ntitle = \"Routing\"\n+++\n```\n\n- one\n- two\n",
		);
		ParseContext::new(&mut app.world_mut().entity_mut(host), &markdown)
			.parse()
			.unwrap();
		let target = serve(&mut app, host);
		adopt(&mut app, host, &target).is_clean().xpect_true();
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
	}

	/// The scene editor opened on a page beside it, the tree the browser
	/// suite edits, answering the editor's root.
	#[cfg(feature = "scene")]
	async fn scene_editor_page(app: &mut App) -> Entity {
		app.install_types::<(CorePlugin, beet_scene::prelude::SceneStorePlugin)>();
		let world = core::mem::take(app.world_mut());
		let (world, _) = crate::widgets::scene_editor::test_ext::editor_in(
			world,
			r#"<div><Instance document="./page"/><SceneEditor/></div>"#,
		)
		.await;
		*app.world_mut() = world;
		for _ in 0..8 {
			app.update();
		}
		crate::widgets::scene_editor::test_ext::editor_root(app.world_mut())
	}

	/// The probe over the scene editor, open on a page: it paints byte-equal
	/// to its SSR.
	#[cfg(feature = "scene")]
	#[beet_core::test(browser)]
	async fn the_scene_editor_paints_byte_equal() {
		let mut app = dom_app();
		let host = scene_editor_page(&mut app).await;
		let target = paint(&mut app, host);
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
	}

	/// The conformance probe over the scene editor: served and parsed by the
	/// browser, it adopts untouched.
	#[cfg(feature = "scene")]
	#[beet_core::test(browser)]
	async fn the_scene_editor_adopts_untouched() {
		let mut app = dom_app();
		let host = scene_editor_page(&mut app).await;
		let target = serve(&mut app, host);
		adopt(&mut app, host, &target).is_clean().xpect_true();
	}

	/// A page holding a [`ForeignChildren`] element, a paragraph inside it
	/// and one after it.
	fn foreign_page(app: &mut App) -> Entity {
		build(app, rsx! {
			<main>
				<beet-island name="comments" {ForeignChildren}>
					<p>"fallback"</p>
				</beet-island>
				<p>"after"</p>
			</main>
		})
	}

	/// A served foreign element is adopted whole, whether the document has
	/// already filled it (a server island's swap landing before the boot)
	/// or not yet: nothing replaced, nothing inside bound or touched, and a
	/// later change to the world's children inside it leaves the document's
	/// alone.
	#[beet_core::test(browser)]
	fn a_served_foreign_element_is_adopted_whole() {
		for swapped in [true, false] {
			let mut app = dom_app();
			let host = foreign_page(&mut app);
			let target = serve(&mut app, host);
			if swapped {
				target
					.query_selector("beet-island")
					.unwrap()
					.unwrap()
					.set_inner_html("<ul><li>swapped</li></ul>");
			}
			let served = target.inner_html();
			adopt(&mut app, host, &target).is_clean().xpect_true();
			target.inner_html().xpect_eq(served.clone());
			let island = element(app.world_mut(), "beet-island");
			app.world().get::<DomNode>(island).xpect_some();
			let fallback = element(app.world_mut(), "p");
			app.world().get::<DomNode>(fallback).xpect_none();
			app.world_mut().entity_mut(fallback).despawn();
			app.update();
			target.inner_html().xpect_eq(served);
		}
	}

	/// A fresh paint paints a foreign element's children as the world holds
	/// them, bound like any element.
	#[beet_core::test(browser)]
	fn a_fresh_foreign_element_paints_its_children() {
		let mut app = dom_app();
		let host = foreign_page(&mut app);
		let target = paint(&mut app, host);
		target
			.inner_html()
			.xpect_eq(ssr_html(app.world_mut(), host));
		let island = element(app.world_mut(), "beet-island");
		app.world().get::<DomNode>(island).xpect_some();
	}
}
