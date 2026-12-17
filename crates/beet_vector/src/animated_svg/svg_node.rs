//! [`SvgNode`], an element tree an animated svg is assembled as before
//! [`XmlWriter`] writes it.
use crate::prelude::*;

/// A node of an svg being assembled: an element, its attributes in order
/// and its children, or text. Spawned into a world of its own to be written
/// by [`XmlWriter`], so markup has one writer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SvgNode {
	/// An element.
	Element(SvgElement),
	/// Text, written escaped.
	Text(SmolStr),
}

/// An element of an [`SvgNode`] tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SvgElement {
	/// Its tag, ie `animate`.
	pub tag: SmolStr,
	/// Its attributes in the order written.
	pub attributes: Vec<(SmolStr, String)>,
	/// Its children in order.
	pub children: Vec<SvgNode>,
}

impl SvgElement {
	/// An element tagged `tag` with nothing in it.
	pub fn new(tag: impl Into<SmolStr>) -> Self {
		Self {
			tag: tag.into(),
			attributes: Vec::new(),
			children: Vec::new(),
		}
	}

	/// This element with the attribute `key` set to `value`.
	pub fn with(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<String>,
	) -> Self {
		self.set(key, value);
		self
	}

	/// This element with `child` as its last child.
	pub fn with_child(mut self, child: impl Into<SvgNode>) -> Self {
		self.children.push(child.into());
		self
	}

	/// Sets the attribute `key` to `value`, replacing one of that name in
	/// place.
	pub fn set(&mut self, key: impl Into<SmolStr>, value: impl Into<String>) {
		let (key, value) = (key.into(), value.into());
		match self.attributes.iter_mut().find(|(held, _)| *held == key) {
			Some((_, held)) => *held = value,
			None => self.attributes.push((key, value)),
		}
	}

	/// The value of the attribute `key`.
	pub fn attribute(&self, key: &str) -> Option<&str> {
		self.attributes
			.iter()
			.find(|(held, _)| held == key)
			.map(|(_, value)| value.as_str())
	}

	/// Removes the attribute `key`, answering its value.
	pub fn remove(&mut self, key: &str) -> Option<String> {
		let index = self.attributes.iter().position(|(held, _)| held == key)?;
		self.attributes.remove(index).1.xsome()
	}

	/// The tree as markup: spawned into a world of its own and written by
	/// [`XmlWriter`].
	pub fn write(&self) -> String {
		let mut world = World::new();
		let root = SvgNode::Element(self.clone()).spawn(&mut world, None);
		world.with_state::<XmlWriter, _>(|writer| writer.write(root))
	}
}

impl From<SvgElement> for SvgNode {
	fn from(element: SvgElement) -> Self { Self::Element(element) }
}

impl SvgNode {
	/// Spawns this node into `world` as markup is held there, a child of
	/// `parent` where given.
	fn spawn(&self, world: &mut World, parent: Option<Entity>) -> Entity {
		let entity = match self {
			Self::Element(element) => {
				let entity =
					world.spawn(Element::new(element.tag.clone())).id();
				let mut written =
					ElementWorldMut::new(world.entity_mut(entity));
				for (key, value) in &element.attributes {
					written.set_attribute(key.clone(), Value::str(value));
				}
				for child in &element.children {
					child.spawn(world, Some(entity));
				}
				entity
			}
			Self::Text(text) => world.spawn(Value::str(text.as_str())).id(),
		};
		if let Some(parent) = parent {
			world.entity_mut(entity).insert(ChildOf(parent));
		}
		entity
	}
}
