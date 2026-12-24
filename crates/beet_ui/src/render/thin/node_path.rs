//! [`NodePath`]: where a node stands in the document a page is parsed to, and
//! [`PageNodes`], which works it out as the page is written.
use beet_core::prelude::*;

/// Where a node stands in a parsed page: the root it is below, then the index
/// of each child node down to it, ie `html`, `head/2` or `body/3/0/1`.
///
/// A script finds the node by its document's `childNodes`, so text and
/// comments count as a parser counts them: texts side by side are one node,
/// and an empty one is none.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct NodePath(SmolStr);

impl NodePath {
	/// The path as text.
	pub fn as_str(&self) -> &str { &self.0 }

	/// The path of this node's child at `index`.
	fn child(&self, index: usize) -> Self {
		Self(format!("{}/{index}", self.0).into())
	}
}

impl core::fmt::Display for NodePath {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.0)
	}
}

/// Where a renderer wrote a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePlace {
	/// Its path, `None` where a browser parses the page to another tree than
	/// was written.
	pub path: Option<NodePath>,
	/// For text, where it starts in its node, in UTF-16 units, zero for an
	/// element.
	pub offset: usize,
}

/// Where each node of a page stands, worked out as a renderer writes them.
///
/// A browser builds what its parser makes of the markup, which is not always
/// the tree that was written: a `<tr>` gains a `<tbody>`, a `<div>` ends the
/// `<p>` it was written in. Where that happens the nodes it moves are given no
/// path rather than a wrong one, and a script checks what it finds at one
/// against what was written, which catches whatever this does not foresee.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PageNodes {
	/// The elements being written, outermost first.
	open: Vec<OpenElement>,
	/// Every entity walked so far, in the order of the page, whether or not
	/// it is written as a node.
	walked: Vec<Entity>,
	/// Every node written so far.
	places: HashMap<Entity, NodePlace>,
	/// How much was written before the head's end tag.
	head_end: Option<usize>,
}

/// An element whose children are being written.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenElement {
	tag: SmolStr,
	/// Its path, `None` where it, or what comes after a child already
	/// written, is moved.
	path: Option<NodePath>,
	/// How many child nodes it holds.
	children: usize,
	/// How long the text node still being written is, in UTF-16 units, `None`
	/// where the last child is no text.
	text: Option<usize>,
}

impl PageNodes {
	/// The longest text one node holds: a browser splits a longer one.
	const TEXT_LIMIT: usize = 65_536;

	/// Where `entity` was written, `None` where it was not.
	pub fn place(&self, entity: Entity) -> Option<&NodePlace> {
		self.places.get(&entity)
	}

	/// Every entity walked, in the order of the page, whether or not it was
	/// written as a node.
	pub fn walked(&self) -> &[Entity] { &self.walked }

	/// Whether a head is being written.
	pub fn in_head(&self) -> bool {
		self.open.iter().any(|element| element.tag == "head")
	}

	/// How much was written before the head's end tag, `None` where the page
	/// has no head.
	pub fn head_end(&self) -> Option<usize> { self.head_end }

	/// `entity` is reached, before any node of its own is written.
	pub fn walk(&mut self, entity: Entity) { self.walked.push(entity); }

	/// An element is written on `entity`, its children after it unless it is
	/// `is_void`.
	pub fn open(&mut self, entity: Entity, tag: &str, is_void: bool) {
		let tag = SmolStr::from(tag.to_ascii_lowercase());
		self.break_moved(&tag);
		let path = match tag.as_str() {
			// a document has one of each, wherever its whitespace falls
			"html" | "head" | "body" => self
				.open
				.last()
				.is_none_or(|parent| parent.path.is_some())
				.then(|| NodePath(tag.clone())),
			_ => self.add_child(),
		};
		self.locate(entity, path.clone(), 0);
		if !is_void {
			self.open.push(OpenElement {
				path: path
					.filter(|_| !Self::OPAQUE.contains(&tag.as_str())),
				tag,
				children: 0,
				text: None,
			});
		}
	}

	/// The end tag of the last element [opened](Self::open) is written, `len`
	/// written before it.
	pub fn close(&mut self, len: usize) {
		if let Some(closed) = self.open.pop()
			&& closed.tag == "head"
		{
			self.head_end = Some(len);
		}
	}

	/// A comment is written.
	pub fn comment(&mut self) { self.add_child(); }

	/// The text of `entity` is written.
	pub fn text(&mut self, entity: Entity, text: &str) {
		if let [.., parent] = self.open.as_slice()
			&& matches!(parent.tag.as_str(), "html" | "head")
			&& !text.trim().is_empty()
		{
			// a head ends at any text, and the page with it
			for element in &mut self.open {
				element.path = None;
			}
		}
		let Some(parent) = self.open.last_mut() else {
			return;
		};
		// a parser drops a newline opening one of these, and rewrites a
		// carriage return and a nul wherever they are
		let opens = parent.children == 0
			&& matches!(parent.tag.as_str(), "pre" | "textarea" | "listing");
		let written = match opens {
			true => text.strip_prefix('\n').unwrap_or(text),
			false => text,
		};
		let foster = matches!(
			parent.tag.as_str(),
			"table" | "thead" | "tbody" | "tfoot" | "tr"
		) && !text.trim().is_empty();
		if foster || text.contains(['\r', '\0']) || opens && written != text {
			parent.path = None;
		}
		let offset = parent.text.unwrap_or_default();
		let len = offset + written.encode_utf16().count();
		if len > Self::TEXT_LIMIT {
			parent.path = None;
		}
		if parent.text.is_none() && !written.is_empty() {
			parent.children += 1;
		}
		if len > 0 {
			parent.text = Some(len);
		}
		let path = parent
			.path
			.as_ref()
			.filter(|_| len > 0)
			.map(|path| path.child(parent.children - 1));
		self.locate(entity, path, offset);
	}

	/// `entity` stands at `path`, one shown twice at neither.
	fn locate(
		&mut self,
		entity: Entity,
		path: Option<NodePath>,
		offset: usize,
	) {
		let path = path.filter(|_| !self.places.contains_key(&entity));
		self.places.insert(entity, NodePlace { path, offset });
	}

	/// The path of the next child of the element being written, no text.
	fn add_child(&mut self) -> Option<NodePath> {
		let parent = self.open.last_mut()?;
		parent.text = None;
		parent.children += 1;
		parent
			.path
			.as_ref()
			.map(|path| path.child(parent.children - 1))
	}

	/// Withhold the path of every node an element `tag`, written here, moves:
	/// those of the elements a parser ends, or adds one inside, before it.
	fn break_moved(&mut self, tag: &str) {
		let Some(moved) = Self::moved_from(&self.open, tag) else {
			return;
		};
		for element in &mut self.open[moved..] {
			element.path = None;
		}
	}

	/// The outermost of the `open` elements whose children are not where they
	/// were written once `tag` is, `None` where a parser moves nothing.
	fn moved_from(open: &[OpenElement], tag: &str) -> Option<usize> {
		let parent = open.last()?;
		let last = open.len() - 1;
		// the nearest open element `find` names, before one that bounds it
		let nearest = |find: &[&str], bounds: &[&str]| {
			open.iter()
				.enumerate()
				.rev()
				.take_while(|(_, element)| {
					!bounds.contains(&element.tag.as_str())
				})
				.find(|(_, element)| find.contains(&element.tag.as_str()))
				.map(|(index, _)| index)
		};
		// what is ended moves the rest of what holds it
		let holder = |ended: usize| Some(ended.saturating_sub(1));
		let inert = matches!(tag, "script" | "template" | "style");
		match parent.tag.as_str() {
			"head" => {
				let is_metadata = inert
					|| matches!(
						tag,
						"base" | "link" | "meta" | "title" | "noscript"
					);
				return (!is_metadata).then_some(0);
			}
			// anything else in a table is moved before it
			"table" => {
				return match tag {
					"caption" | "colgroup" | "thead" | "tbody" | "tfoot" => None,
					"tr" | "col" => Some(last),
					_ if inert => None,
					_ => holder(last),
				};
			}
			"thead" | "tbody" | "tfoot" if tag != "tr" && !inert => {
				return nearest(&["table"], &[]).and_then(holder);
			}
			"tr" if !matches!(tag, "td" | "th") && !inert => {
				return nearest(&["table"], &[]).and_then(holder);
			}
			"select" | "optgroup" | "option"
				if !matches!(tag, "option" | "optgroup" | "hr") && !inert
					|| tag == "option" && parent.tag == "option" =>
			{
				return holder(last);
			}
			_ => {}
		}
		match tag {
			"tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "caption"
			| "col" | "colgroup" => {
				// a table part outside its table is dropped
				let in_table = matches!(
					parent.tag.as_str(),
					"table" | "thead" | "tbody" | "tfoot" | "tr" | "colgroup"
				);
				(!in_table).then_some(last)
			}
			"li" => nearest(&["li"], &["ul", "ol", "menu"]).and_then(holder),
			"dt" | "dd" => nearest(&["dt", "dd"], &["dl"]).and_then(holder),
			"a" => nearest(&["a"], Self::SCOPE).and_then(holder),
			"button" => nearest(&["button"], Self::SCOPE).and_then(holder),
			"form" => nearest(&["form"], &["template"]).and_then(holder),
			"h1" | "h2" | "h3" | "h4" | "h5" | "h6"
				if matches!(
					parent.tag.as_str(),
					"h1" | "h2" | "h3" | "h4" | "h5" | "h6"
				) =>
			{
				holder(last)
			}
			_ => None,
		}
		.or_else(|| {
			Self::ENDS_PARAGRAPH
				.contains(&tag)
				.then(|| {
					nearest(
						&["p"],
						&[Self::SCOPE, &["button"]].concat(),
					)
				})
				.flatten()
				.and_then(holder)
		})
	}

	/// The elements whose children are no nodes of the page, or none a script
	/// may write: a template's are its content's, and the rest hold text that
	/// is run, applied or typed over.
	const OPAQUE: &[&str] = &[
		"template", "noscript", "iframe", "noembed", "noframes", "script",
		"style", "textarea",
	];

	/// The elements a parser looks no further out than, for one to end.
	const SCOPE: &[&str] = &[
		"table",
		"td",
		"th",
		"caption",
		"template",
		"object",
		"marquee",
		"applet",
		"foreignobject",
		"html",
	];

	/// The elements whose start tag ends the paragraph they are written in.
	const ENDS_PARAGRAPH: &[&str] = &[
		"address",
		"article",
		"aside",
		"blockquote",
		"center",
		"dd",
		"details",
		"dialog",
		"dir",
		"div",
		"dl",
		"dt",
		"fieldset",
		"figcaption",
		"figure",
		"footer",
		"form",
		"h1",
		"h2",
		"h3",
		"h4",
		"h5",
		"h6",
		"header",
		"hgroup",
		"hr",
		"li",
		"listing",
		"main",
		"menu",
		"nav",
		"ol",
		"p",
		"plaintext",
		"pre",
		"search",
		"section",
		"summary",
		"table",
		"ul",
		"xmp",
	];
}

#[cfg(test)]
mod test {
	use super::*;

	/// The path `nodes` gives `entity` and where its text starts.
	fn at(nodes: &PageNodes, entity: Entity) -> Option<(String, usize)> {
		let place = nodes.place(entity).unwrap();
		place
			.path
			.as_ref()
			.map(|path| (path.to_string(), place.offset))
	}

	/// The nodes of a page whose body holds what `write` writes, and the
	/// entities it wrote.
	fn body<const N: usize>(
		write: impl FnOnce(&mut PageNodes, &[Entity; N]),
	) -> (PageNodes, [Entity; N]) {
		let mut world = World::new();
		let [html, head, body] =
			core::array::from_fn(|_| world.spawn_empty().id());
		let entities = core::array::from_fn(|_| world.spawn_empty().id());
		let mut nodes = PageNodes::default();
		nodes.open(html, "html", false);
		nodes.open(head, "head", false);
		nodes.close(7);
		nodes.open(body, "body", false);
		write(&mut nodes, &entities);
		(nodes, entities)
	}

	/// Texts side by side are one node, counted in a script's units, and a
	/// comment ends it.
	#[beet_core::test]
	fn counts_nodes_as_a_parser_does() {
		let (nodes, [label, count, empty, image, after, last]) =
			body(|nodes, [label, count, empty, image, after, last]| {
				nodes.text(*label, "🥁 ");
				nodes.text(*count, "3");
				nodes.comment();
				nodes.text(*empty, "");
				nodes.open(*image, "img", true);
				nodes.text(*after, "after");
				nodes.open(*last, "p", false);
			});
		nodes.head_end().xpect_eq(Some(7));
		at(&nodes, label).xpect_eq(Some(("body/0".into(), 0)));
		at(&nodes, count).xpect_eq(Some(("body/0".into(), 3)));
		at(&nodes, empty).xpect_none();
		at(&nodes, image).xpect_eq(Some(("body/2".into(), 0)));
		at(&nodes, after).xpect_eq(Some(("body/3".into(), 0)));
		at(&nodes, last).xpect_eq(Some(("body/4".into(), 0)));
	}

	/// What a parser moves has no path, and what it leaves alone keeps its
	/// own.
	#[beet_core::test]
	fn locates_nothing_a_parser_moves() {
		// each pair is written inside the last
		let last_of = |tags: &[&str]| {
			let (nodes, entities) = body::<4>(|nodes, entities| {
				for (tag, entity) in tags.iter().zip(entities) {
					nodes.open(*entity, tag, false);
				}
			});
			let last = entities[tags.len() - 1];
			at(&nodes, last).map(|(path, _)| path)
		};
		for tags in [
			&["table", "tr"][..],
			&["table", "div"],
			&["table", "tbody", "tr", "p"],
			&["p", "div"],
			&["p", "span", "ul"],
			&["a", "em", "a"],
			&["ul", "li", "li"],
			&["button", "button"],
			&["div", "td"],
			&["h1", "h2"],
			&["template", "p"],
			&["select", "p"],
		] {
			last_of(tags).xpect_none();
		}
		for tags in [
			&["table", "tbody", "tr", "td", "div"][..],
			&["p", "button", "div"],
			&["ul", "li", "ul", "li"],
			&["div", "p", "a"],
			&["h1", "a", "em"],
		] {
			last_of(tags).xpect_some();
		}
	}
}
