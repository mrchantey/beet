//! Rendering a tree as XML with [`XmlRenderer`] and [`XmlWriter`].
//! Text and attributes use [`html_ext::escape_xml_text`] and
//! [`html_ext::escape_xml_attribute`], shared with Office package writers.
use crate::prelude::*;
use beet_core::prelude::*;

/// Writes a tree as the XML it reads as, every node kept and an empty element
/// as `<name/>`, so a `.xml` file writes back as it was read. Answers
/// [`MediaType::Xml`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct XmlRenderer;

impl DocRenderer for XmlRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Xml] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		cx.check_accepts(&[MediaType::Xml])?;
		let entity = cx.entity;
		let text = cx
			.world
			.with_state::<XmlWriter, _>(|writer| writer.write(entity));
		MediaBytes::new_string(MediaType::Xml, text).xok()
	}
}

impl Installer for XmlRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

/// Writes a tree as XML: an element from its [`Element`] and [`Attribute`]s,
/// text from its [`Value`], and a comment, doctype, CDATA section or
/// processing instruction as itself. An entity with no element, ie a parse
/// root or a fragment, is written through, its children in place, and a [`Portal`] as the tree it transcludes.
#[derive(SystemParam)]
pub struct XmlWriter<'w, 's> {
	nodes: Query<'w, 's, BsxNode<'static>>,
	attributes: Query<'w, 's, (&'static Attribute, Option<&'static Value>)>,
	tree: RenderTreeQuery<'w, 's>,
}

type BsxNode<'a> = (
	Option<&'a Element>,
	Option<&'a Attributes>,
	Option<&'a Value>,
	Option<&'a Comment>,
	Option<&'a Doctype>,
	Option<&'a CData>,
	Option<&'a ProcessingInstruction>,
);

impl XmlWriter<'_, '_> {
	/// `entity` and its subtree as XML.
	pub fn write(&self, entity: Entity) -> String {
		self.write_with(entity, &|_| Vec::new())
	}

	/// [`Self::write`], each element also given the attributes `extra`
	/// answers for it, which replace its own of the same name, ie the looks
	/// a raster reads from the cascade.
	pub fn write_with(
		&self,
		entity: Entity,
		extra: &dyn Fn(Entity) -> Vec<(SmolStr, String)>,
	) -> String {
		let mut out = String::new();
		self.write_node(entity, extra, &mut out);
		out
	}

	fn write_node(
		&self,
		entity: Entity,
		extra: &dyn Fn(Entity) -> Vec<(SmolStr, String)>,
		out: &mut String,
	) {
		let entity = self.tree.resolve(entity);
		let Ok((
			element,
			attributes,
			value,
			comment,
			doctype,
			cdata,
			instruction,
		)) = self.nodes.get(entity)
		else {
			return;
		};
		if let Some(doctype) = doctype {
			out.push_str("<!DOCTYPE ");
			out.push_str(doctype);
			out.push('>');
		}
		if let Some(comment) = comment {
			out.push_str("<!--");
			out.push_str(comment);
			out.push_str("-->");
		}
		if let Some(instruction) = instruction {
			out.push_str("<?");
			out.push_str(instruction);
			out.push_str("?>");
		}
		if let Some(cdata) = cdata {
			out.push_str("<![CDATA[");
			out.push_str(cdata);
			out.push_str("]]>");
		}
		match (element, value) {
			(Some(element), _) => {
				self.open(element.tag(), out);
				let extra_attributes = extra(entity);
				for attribute in attributes.iter().flat_map(|list| list.iter())
				{
					if let Ok((key, value)) = self.attributes.get(attribute)
						&& !extra_attributes
							.iter()
							.any(|(extra, _)| extra.as_str() == key.as_str())
					{
						let value = value
							.filter(|value| !value.is_null())
							.map(ToString::to_string)
							.unwrap_or_default();
						Self::write_attribute(key, &value, out);
					}
				}
				for (key, value) in &extra_attributes {
					Self::write_attribute(key, value, out);
				}
				self.close_children(element.tag(), entity, extra, out);
			}
			(None, Some(value)) => {
				out.push_str(&html_ext::escape_xml_text(&value.to_string()))
			}
			(None, None) => {
				for child in self.tree.children(entity) {
					self.write_node(child, extra, out);
				}
			}
		}
	}

	fn open(&self, name: &str, out: &mut String) {
		out.push('<');
		out.push_str(name);
	}

	/// Writes `entity`'s children after an open tag's attributes and closes
	/// it, an element that wrote nothing as `<name/>`.
	fn close_children(
		&self,
		name: &str,
		entity: Entity,
		extra: &dyn Fn(Entity) -> Vec<(SmolStr, String)>,
		out: &mut String,
	) {
		out.push('>');
		let start = out.len();
		for child in self.tree.children(entity) {
			self.write_node(child, extra, out);
		}
		match out.len() == start {
			true => {
				out.pop();
				out.push_str("/>");
			}
			false => {
				out.push_str("</");
				out.push_str(name);
				out.push('>');
			}
		}
	}

	/// Writes ` name="value"`, the value escaped for an attribute.
	pub(crate) fn write_attribute(name: &str, value: &str, out: &mut String) {
		out.push(' ');
		out.push_str(name);
		out.push_str("=\"");
		out.push_str(&html_ext::escape_xml_attribute(value));
		out.push('"');
	}
}

#[cfg(test)]
#[cfg(feature = "scene")]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	#[cfg(feature = "scene")]
	use beet_scene::prelude::*;

	/// Every lexical form the writer chooses is the one Office writes, so a
	/// document written that way round-trips byte for byte: the declaration,
	/// namespaces, whitespace kept where it is text, references, CDATA,
	/// comments and processing instructions.
	const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<t:root xmlns:t=\"urn:t\" xmlns:u=\"urn:u\" a=\"1 &amp; 2 &lt; 3 &quot;q&quot;\" b=\"x&#x9;&#xA;&#xD;y\"><t:p xml:space=\"preserve\">  two  spaces </t:p>\n\t<u:empty/><![CDATA[<raw> & ]]><!-- note --><?pi data?>&lt;tag&gt; &amp; text<Upper Mixed=\"1\"/></t:root>";

	fn parse(xml: &str) -> (World, Entity) {
		let mut world = ParsePlugin.into_world();
		let entity = spawn_xml(&mut world, xml);
		(world, entity)
	}

	/// `xml` parsed into a fresh entity of `world`.
	fn spawn_xml(world: &mut World, xml: &str) -> Entity {
		let entity = world.spawn_empty().id();
		ParseContext::new(
			&mut world.entity_mut(entity),
			&MediaBytes::new_string(MediaType::Xml, xml.into()),
		)
		.parse()
		.unwrap();
		entity
	}

	fn write(world: &mut World, entity: Entity) -> String {
		XmlRenderer
			.render(&mut RenderContext::new(
				world,
				entity,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	#[beet_core::test]
	fn round_trips_plain_xml() {
		let (mut world, entity) = parse(XML);
		write(&mut world, entity).xpect_eq(XML);
	}

	/// An edit to the markup is written: a value changed and an element
	/// removed.
	#[beet_core::test]
	fn writes_edits() {
		let (mut world, entity) = parse("<a><b>one</b><c/></a>");
		let root = world.entity(entity).get::<Children>().unwrap()[0];
		let children = world.entity(root).get::<Children>().unwrap().to_vec();
		let text = world.entity(children[0]).get::<Children>().unwrap()[0];
		world.entity_mut(text).insert(Value::str("two & three"));
		world.entity_mut(children[1]).despawn();
		write(&mut world, entity).xpect_eq("<a><b>two &amp; three</b></a>");
	}

	/// A [`Portal`] is written as the tree it transcludes, in place.
	#[beet_core::test]
	fn writes_through_a_portal() {
		let (mut world, entity) = parse("<a/>");
		let content = spawn_xml(&mut world, "<b>c</b>");
		let root = world.entity(entity).get::<Children>().unwrap()[0];
		world.spawn((Portal::new(content), ChildOf(root)));
		write(&mut world, entity).xpect_eq("<a><b>c</b></a>");
	}
}
