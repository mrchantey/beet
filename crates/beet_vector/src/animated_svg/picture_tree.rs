//! [`PictureTree`], a picture's elements as written at one instant, and
//! [`PictureUnion`], every element a timeline ever shows, each with the
//! span it is shown for.
use crate::prelude::*;
use core::time::Duration;

/// A picture's elements as a rasterizer reads them at one instant, each
/// with its identity across instants.
#[derive(Debug, Clone)]
pub(crate) struct PictureTree {
	/// The outermost `<svg>`.
	pub root: PictureElement,
}

/// One element of a [`PictureTree`].
#[derive(Debug, Clone)]
pub(crate) struct PictureElement {
	/// Who it is across instants: the identities of the elements it is
	/// within, then its place in its scene, else its index among its
	/// parent's elements, so an entity moved to another parent is another
	/// element.
	pub identity: SmolStr,
	/// Its place in the scene the timeline is keyed by, `None` for one the
	/// scene never keyed, which no edit names.
	pub place: Option<SceneAddress>,
	/// The entity it is at this instant.
	pub entity: Entity,
	/// Its tag.
	pub tag: SmolStr,
	/// Its attributes as a rasterizer reads them, looks written in.
	pub attributes: Vec<(SmolStr, String)>,
	/// Where a shape is placed and transformed, `None` for any other
	/// element, whose `Transform` is never written.
	pub transform: Option<ShapeTransform>,
	/// Its children in order.
	pub children: Vec<PictureNode>,
}

/// A child of a [`PictureElement`].
#[derive(Debug, Clone)]
pub(crate) enum PictureNode {
	/// An element.
	Element(PictureElement),
	/// Text.
	Text(SmolStr),
}

/// Where a shape is placed and how it is transformed, what its `transform`
/// is written from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShapeTransform {
	/// The translation its placement adds.
	pub placed: Vec2,
	/// Its own transform.
	pub transform: Transform,
}

/// Walks a picture as [`XmlWriter`] does, an entity with no element written
/// through and a portal as the tree it transcludes, reading each element as
/// a rasterizer does.
#[derive(SystemParam)]
pub(crate) struct PictureWalk<'w, 's> {
	markup: SvgRasterMarkup<'w, 's>,
	tree: RenderTreeQuery<'w, 's>,
	elements: Query<'w, 's, &'static Element>,
	texts: Query<'w, 's, &'static Value, Without<Element>>,
	shapes: Query<
		'w,
		's,
		(Option<&'static ShapeBounds>, Option<&'static Transform>),
		With<ShapeWriter>,
	>,
}

impl PictureWalk<'_, '_> {
	/// The tree of the `<svg>` `view`, its identities unset, each paint as
	/// `paints` asks.
	fn tree(&self, view: Entity, paints: SvgPaints) -> Option<PictureElement> {
		let view = self.tree.resolve(view);
		self.element(view, true, paints)
	}

	/// `entity` read as an element, `None` where it is none.
	fn element(
		&self,
		entity: Entity,
		root: bool,
		paints: SvgPaints,
	) -> Option<PictureElement> {
		let element = self.elements.get(entity).ok()?;
		let mut children = Vec::new();
		for child in self.tree.children(entity) {
			self.children(child, paints, &mut children);
		}
		PictureElement {
			identity: default(),
			place: None,
			entity,
			tag: element.tag().into(),
			attributes: self.markup.attributes(entity, root, paints),
			transform: self.shapes.get(entity).ok().map(
				|(bounds, transform)| ShapeTransform {
					placed: bounds.map_or(Vec2::ZERO, |bounds| bounds.placed),
					transform: transform.copied().unwrap_or_default(),
				},
			),
			children,
		}
		.xsome()
	}

	/// The nodes `entity` writes into its parent's children.
	fn children(
		&self,
		entity: Entity,
		paints: SvgPaints,
		out: &mut Vec<PictureNode>,
	) {
		let entity = self.tree.resolve(entity);
		if let Some(element) = self.element(entity, false, paints) {
			out.push(PictureNode::Element(element));
		} else if let Ok(text) = self.texts.get(entity) {
			if !text.is_null() {
				out.push(PictureNode::Text(text.to_string().into()));
			}
		} else {
			for child in self.tree.children(entity) {
				self.children(child, paints, out);
			}
		}
	}
}

impl PictureTree {
	/// The picture `view` as `world` holds it now, each element placed in the
	/// scene activated at `site` where given, each paint as `paints` asks.
	///
	/// # Errors
	/// Errors where `view` is no element.
	pub fn read(
		world: &mut World,
		view: Entity,
		site: Option<Entity>,
		paints: SvgPaints,
	) -> Result<Self> {
		let mut root = world
			.with_state::<PictureWalk, _>(|walk| walk.tree(view, paints))
			.ok_or_else(|| {
				bevyhow!("{view} is no `<svg>`, so it has no picture")
			})?;
		root.identify(world, site, "", 0);
		Self { root }.xok()
	}

	/// The element `entity` is, `None` where it is not in the picture.
	pub fn find(&self, entity: Entity) -> Option<&PictureElement> {
		self.root.find(entity)
	}

	/// The element `entity` alone as `world` holds it now, the outermost
	/// `<svg>` where `root`, its identity unset, each paint as `paints` asks.
	///
	/// # Errors
	/// Errors where `entity` is no element.
	pub fn element(
		world: &mut World,
		entity: Entity,
		root: bool,
		paints: SvgPaints,
	) -> Result<PictureElement> {
		world
			.with_state::<PictureWalk, _>(|walk| {
				walk.element(entity, root, paints)
			})
			.ok_or_else(|| bevyhow!("{entity} is no element"))
	}
}

impl PictureElement {
	/// Sets the identity and place of this element and each beneath it, this
	/// the `index`th element of the one identified `parent`.
	fn identify(
		&mut self,
		world: &World,
		site: Option<Entity>,
		parent: &str,
		index: usize,
	) {
		self.place = site.and_then(|site| {
			SceneTarget::place_within(world, site, self.entity).ok()
		});
		let step = match &self.place {
			Some(place) => place.to_string(),
			None => format!("#{index}"),
		};
		self.identity = format!("{parent}/{step}").into();
		let identity = self.identity.clone();
		for (index, child) in self.elements_mut().enumerate() {
			child.identify(world, site, &identity, index);
		}
	}

	/// The element `entity` is, this or one beneath it.
	pub fn find(&self, entity: Entity) -> Option<&PictureElement> {
		if self.entity == entity {
			return Some(self);
		}
		self.elements().find_map(|child| child.find(entity))
	}

	/// The element of `identity`, this or one beneath it.
	pub fn find_identity(&self, identity: &str) -> Option<&PictureElement> {
		if self.identity == identity {
			return Some(self);
		}
		self.elements()
			.find_map(|child| child.find_identity(identity))
	}

	/// The elements among its children.
	pub fn elements(&self) -> impl Iterator<Item = &PictureElement> {
		self.children.iter().filter_map(|child| match child {
			PictureNode::Element(element) => Some(element),
			PictureNode::Text(_) => None,
		})
	}

	/// The elements among its children, to change.
	fn elements_mut(&mut self) -> impl Iterator<Item = &mut PictureElement> {
		self.children.iter_mut().filter_map(|child| match child {
			PictureNode::Element(element) => Some(element),
			PictureNode::Text(_) => None,
		})
	}

	/// Its text, its text children joined.
	pub fn text(&self) -> String {
		self.children
			.iter()
			.filter_map(|child| match child {
				PictureNode::Text(text) => Some(text.as_str()),
				PictureNode::Element(_) => None,
			})
			.collect()
	}
}

/// Every element a timeline shows, merged from the pictures it is at between
/// structural edits: each element as it was first shown, beside the span it
/// is shown for, so an element inserted partway is there from the start and
/// shown from its time, one removed is shown until its time, and one moved is
/// two, one under each parent.
#[derive(Debug, Clone)]
pub(crate) struct PictureUnion {
	/// The outermost `<svg>`.
	pub root: UnionElement,
}

/// One element of a [`PictureUnion`].
#[derive(Debug, Clone)]
pub(crate) struct UnionElement {
	/// The element as first shown, its children replaced by
	/// [`Self::children`].
	pub element: PictureElement,
	/// Its children in order, its text as first shown.
	pub children: Vec<UnionNode>,
	/// When it is shown from.
	pub start: Duration,
	/// When it stops being shown, `None` where it is shown to the end.
	pub end: Option<Duration>,
}

/// A child of a [`UnionElement`].
#[derive(Debug, Clone)]
pub(crate) enum UnionNode {
	/// An element.
	Element(UnionElement),
	/// Text.
	Text(SmolStr),
}

impl PictureUnion {
	/// The union of `trees`, each the picture from its instant until the
	/// next's.
	///
	/// # Errors
	/// Errors where no tree is given, or two disagree on the outermost
	/// `<svg>`.
	pub fn new(trees: Vec<(Duration, PictureTree)>) -> Result<Self> {
		let ends = trees
			.iter()
			.skip(1)
			.map(|(start, _)| Some(*start))
			.chain([None])
			.collect::<Vec<_>>();
		let mut trees = trees.into_iter().zip(ends);
		let Some(((start, first), end)) = trees.next() else {
			bevybail!("a picture is shown at one instant at least");
		};
		let mut root = UnionElement::new(first.root, start, end);
		for ((start, tree), end) in trees {
			if tree.root.identity != root.element.identity {
				bevybail!("the outermost `<svg>` of a picture never changes");
			}
			root.end = end;
			root.merge(tree.root.children, start, end);
		}
		Self { root }.xok()
	}
}

impl UnionElement {
	/// Whether this and everything within it is shown throughout.
	pub fn is_still(&self) -> bool {
		self.start.is_zero()
			&& self.end.is_none()
			&& self.children.iter().all(|child| match child {
				UnionNode::Element(child) => child.is_still(),
				UnionNode::Text(_) => true,
			})
	}

	/// `element` first shown from `start` until `end`.
	fn new(
		mut element: PictureElement,
		start: Duration,
		end: Option<Duration>,
	) -> Self {
		let children = core::mem::take(&mut element.children)
			.into_iter()
			.map(|child| match child {
				PictureNode::Element(child) => {
					UnionNode::Element(Self::new(child, start, end))
				}
				PictureNode::Text(text) => UnionNode::Text(text),
			})
			.collect();
		Self {
			element,
			children,
			start,
			end,
		}
	}

	/// Merges `children`, shown from `start` until `end`: an element shown
	/// until `start` is shown on, any other is new, placed after the one
	/// before it.
	fn merge(
		&mut self,
		children: Vec<PictureNode>,
		start: Duration,
		end: Option<Duration>,
	) {
		let mut cursor = 0;
		for child in children {
			let PictureNode::Element(child) = child else {
				continue;
			};
			let shown = self.children.iter().position(|held| match held {
				UnionNode::Element(held) => {
					held.element.identity == child.identity
						&& held.end == Some(start)
				}
				UnionNode::Text(_) => false,
			});
			match shown {
				Some(index) => {
					if let UnionNode::Element(held) = &mut self.children[index]
					{
						held.end = end;
						held.merge(child.children, start, end);
					}
					cursor = index + 1;
				}
				None => {
					self.children.insert(
						cursor.min(self.children.len()),
						UnionNode::Element(Self::new(child, start, end)),
					);
					cursor += 1;
				}
			}
		}
	}
}
