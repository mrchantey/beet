//! Core query types for the layout engine and every surface's paint.
//!
//! Provides [`LayoutNode`] (a flat per-node style view without children),
//! and [`LayoutNodeQuery`] (the shared system parameter).

use crate::prelude::*;
// explicit imports shadow the bevy_ui types of the same name that leak through
// `beet_core::prelude` when `bevy_default` is co-enabled.
use crate::input::ScrollPosition;
use crate::style::*;
use beet_core::prelude::*;
use bevy::math::IRect;
use bevy::math::UVec2;

/// Per-node flat style view, without children.
///
/// Children are traversed separately through the [`LayoutTree`] flow.
/// A new instance is created per node during each render phase.
pub(crate) struct LayoutNode<'a> {
	pub entity: Entity,
	intrinsic_size: &'a IntrinsicSize,
	layout_rect: &'a LayoutRect,
	element: Option<&'a Element>,
	value: Option<&'a Value>,
	visual: Option<&'a VisualStyle>,
	layout: Option<&'a LayoutStyle>,
	box_style: Option<&'a BoxStyle>,
	hyperlink: Option<&'a Hyperlink>,
	marker: Option<&'a Marker>,
	scroll: Option<&'a ScrollPosition>,
	position: Option<&'a PositionStyle>,
	scrollbar: Option<&'a ScrollbarStyle>,
	transition: Option<&'a VisualTransition>,
	kitty: Option<&'a KittyImage>,
	aspect: Option<&'a IntrinsicAspect>,
	drawing: Option<&'a CellDrawing>,
	picture: Option<&'a PixelFrame>,
	subject: Option<ViewContent<'a>>,
	focused: bool,
	typing: bool,
	caret: Option<&'a TextCaret>,
	hint: Option<String>,
}

/// Whether a control's value is nothing typed: a null, or an empty string.
fn nothing_typed(value: &Value) -> bool {
	value.is_null() || value.to_string().is_empty()
}

impl LayoutNode<'_> {
	/// The node's displayed [`Value`]: a text leaf's content, or a form
	/// control's bound value. An element's own `Value` is otherwise binding
	/// state, never painted as text.
	///
	/// A **control** with nothing in it — a null, which for a control is nothing
	/// typed rather than the word "null", or an empty string — displays nothing
	/// and reads as its own empty box, while a bound text node reads its null as
	/// the value it is (a view is total where an editor is empty). The same rule
	/// the render walker applies, so an optional field reads the same in the
	/// terminal as it serves. A control generating a [`Marker`] is exempt: a
	/// `<select>`'s empty value is submission state and its marker label is what
	/// paints.
	pub fn value(&self) -> Option<&Value> {
		self.element
			.is_none_or(|element| element.displays_value())
			.then_some(self.value)
			.flatten()
			.filter(|value| {
				self.element.is_none()
					|| self.marker.is_some()
					|| !nothing_typed(value)
			})
	}

	/// Whether this node is an `<input>` painted as the [`Marker`] the
	/// decorator gives it alone (a checkbox's `[x]` box, a range's track, a
	/// color's swatch): a control that flows on its label's line as text,
	/// where every other is an atomic box.
	pub fn is_marker_input(&self) -> bool {
		self.element.is_some_and(|element| element.tag() == "input")
			&& self.marker.is_some()
	}

	/// Whether this node is a form control, ie displays and edits its own
	/// [`Value`] rather than carrying text content.
	pub fn is_control(&self) -> bool {
		self.element.is_some_and(|element| element.displays_value())
	}

	/// Whether this node's content is text of its own to measure and paint: a
	/// bound [`value`](Self::value), or a control, which with nothing typed
	/// displays no value yet still reserves its caret cell. The one rule the
	/// measure and the layout dispatch on, so they agree on a control's rows.
	pub fn has_own_text(&self) -> bool {
		self.value().is_some() || self.is_control()
	}

	/// Whether this node holds keyboard focus, ie the next keystroke edits it.
	/// Read straight off the marker rather than the
	/// [`Focused`](crate::prelude::ElementState) style state, so the caret paints
	/// in the same frame focus moves, with no cascade round trip.
	pub fn is_focused(&self) -> bool { self.focused }

	/// Whether this is a control whose value is the text typed in it. A
	/// `<select>` or checkbox is none, its [`Marker`] being state to read rather
	/// than text to type.
	pub fn is_text_field(&self) -> bool {
		self.is_control() && self.marker().is_none()
	}

	/// How far what an empty field asks for fades into what is beneath it.
	pub const HINT_FADE: f32 = 0.55;

	/// What a text field asks for, shown while nothing is typed in it: its
	/// `placeholder`, else its `aria-label`, which names a field no text on the
	/// page does.
	pub fn hint(&self) -> Option<&str> { self.hint.as_deref() }

	/// Whether a caret paints in this node's text, a text field holding focus.
	pub fn takes_caret(&self) -> bool {
		self.is_focused() && self.is_text_field()
	}

	/// The bytes of `text`, what this node shows, before its caret.
	pub fn caret_offset(&self, text: &str) -> usize {
		self.caret.copied().unwrap_or_default().offset_in(text)
	}

	/// Whether this is a table cell being typed in, whose caret is in the text
	/// it flows.
	pub fn is_cell_typed_in(&self) -> bool { self.typing }

	pub fn intrinsic_size(&self) -> UVec2 { self.intrinsic_size.0 }
	pub fn layout_rect(&self) -> IRect { self.layout_rect.0 }

	/// This node's own scroll offset (zero when not a scroll container), the
	/// distance the paint pass translates its descendants by.
	pub fn scroll_offset(&self) -> bevy::math::IVec2 {
		self.scroll.map(|scroll| scroll.offset).unwrap_or_default()
	}

	/// Whether this node is a scroll container (has a [`ScrollPosition`]).
	pub fn is_scroll_container(&self) -> bool { self.scroll.is_some() }

	/// Resolved positioning, defaulting to static with no insets.
	pub fn position_style(&self) -> PositionStyle {
		self.position.copied().unwrap_or_default()
	}

	/// Resolved scrollbar styling, defaulting to the renderer defaults.
	pub fn scrollbar_style(&self) -> ScrollbarStyle {
		self.scrollbar.copied().unwrap_or_default()
	}

	/// return option here, allows for computation skips
	pub fn box_style(&self) -> Option<&BoxStyle> { self.box_style }
	/// Resolved layout style, defaulting to [`LAYOUT_STYLE_DEFAULT`].
	pub fn layout_style(&self) -> &LayoutStyle {
		self.layout.unwrap_or(&LAYOUT_STYLE_DEFAULT)
	}

	/// The visual style to display: the in-flight [`VisualTransition`] value
	/// when the element is transitioning, else the resolved target style,
	/// defaulting to [`VisualStyle::DEFAULT`].
	pub fn visual_style(&self) -> &VisualStyle {
		self.transition
			.map(|transition| &transition.current)
			.unwrap_or_else(|| self.visual.unwrap_or(&VisualStyle::DEFAULT))
	}

	/// OSC-8 hyperlink target, if this element is an `<a>`/`<img>`.
	pub fn hyperlink(&self) -> Option<&str> {
		self.hyperlink.map(|link| link.0.as_str())
	}

	/// Generated leading content (bullet, quote bar, rule, alt text), if any.
	pub fn marker(&self) -> Option<&str> {
		self.marker.map(|marker| marker.0.as_str())
	}

	/// The kitty-graphics raster backing this `<img>`, if attached.
	pub fn kitty_image(&self) -> Option<&KittyImage> { self.kitty }

	/// The aspect this replaced box keeps, ie an `<svg>` its surface draws.
	pub fn intrinsic_aspect(&self) -> Option<&IntrinsicAspect> { self.aspect }

	/// The picture this replaced box is painted as, in character cells.
	pub fn cell_drawing(&self) -> Option<&CellDrawing> { self.drawing }

	/// The picture this `<img>` is drawn from on a surface of pixels, if
	/// attached.
	pub fn picture(&self) -> Option<&PixelFrame> { self.picture }

	/// What the subject this view shows gives it, `None` for any other node
	/// and before the subject gives anything.
	pub fn view_content(&self) -> Option<ViewContent<'_>> { self.subject }

	/// The units of `surface` what the subject of this view gives takes,
	/// whatever the view's own box, see [`view_content`](Self::view_content).
	pub fn view_content_size(&self, surface: SurfaceContext) -> Option<UVec2> {
		self.subject.map(|content| {
			ContentUnit::new(content, self, surface).to_surface(content.size())
		})
	}

	/// The box the raster this node is painted as takes within `bounds`, a
	/// missing axis of `width` and `height` following its aspect: a
	/// terminal's [`KittyImage`] or a pixel surface's [`picture`](Self::picture),
	/// `None` for any other node.
	pub fn raster_size(
		&self,
		width: Option<u32>,
		height: Option<u32>,
		bounds: CellBounds,
		surface: SurfaceContext,
	) -> Option<UVec2> {
		match (self.kitty, self.picture) {
			(Some(image), _) => {
				Some(image.cell_size_constrained(width, height, bounds))
			}
			(None, Some(picture)) => {
				// a css px each where neither axis is set, narrowed to its
				// column
				let scale = surface.metrics.size;
				let natural = UVec2::new(
					scale.x.quantize(picture.size().x as f32) as u32,
					scale.y.quantize(picture.size().y as f32) as u32,
				);
				let width = width.or_else(|| {
					height.is_none().then(|| natural.x.min(bounds.cols))
				});
				IntrinsicAspect(natural.as_vec2())
					.size(width, height, bounds.cols)
					.xsome()
			}
			(None, None) => None,
		}
	}

	/// Whether this node is a terminal's raster with no explicit `width`: a
	/// replaced box layout contains within its column and its scroll port, so
	/// it is never overflow of the rect it is given (its measured
	/// [`IntrinsicSize`] is the raster bounded only by the viewport), and a
	/// scroll container around it reserves no gutter for it.
	pub fn is_auto_width_raster(&self) -> bool {
		self.kitty.is_some() && self.has_auto_width()
	}

	fn has_auto_width(&self) -> bool {
		self.box_style.is_none_or(|style| style.width.is_none())
	}

	/// The size this node asks of a scroll container around it past the rect
	/// it was given: none for a view, which clips or scrolls its own content,
	/// nor for a pixel surface's picture narrowed to its column, whose rect is as
	/// tall as it draws.
	pub fn overflow_size(&self) -> UVec2 {
		match self.subject.is_some()
			|| (self.picture.is_some() && self.has_auto_width())
		{
			true => UVec2::ZERO,
			false => self.intrinsic_size(),
		}
	}

	/// Flexbox config from the layout style.
	pub fn flexbox(&self) -> &FlexBox { &self.layout_style().flex_box }

	/// Whether this node is inline-level content: a text [`Value`] leaf or an
	/// element with `display: inline`. Inline-level children cause their
	/// container to establish an inline formatting context.
	pub fn is_inline_level(&self) -> bool {
		self.value().is_some() || self.layout_style().display == Display::Inline
	}

	/// Whether this node is a bare text leaf: a tag-less [`Value`] carrier. Its
	/// resolved `display` is inherited from the nearest ancestor element (a
	/// tag-less node has no display of its own), so a sizing dispatch must
	/// check this first — eg text directly inside a flex footer inherits
	/// `flex`, and dispatching it as a (childless) flex container would
	/// measure it to nothing.
	pub fn is_text_leaf(&self) -> bool {
		self.element.is_none() && self.value.is_some()
	}

	pub(crate) fn child_nodes<'a>(
		&'a self,
		query: &'a LayoutNodeQuery,
	) -> impl 'a + Iterator<Item = LayoutNode<'a>> {
		// `display: none` children are removed from layout: skipping them here
		// means they reserve no space (measure) and are never assigned a rect
		// (layout), so the subtree is neither sized nor painted. A child that is a
		// [`Portal`] holder is resolved to the entity it renders in place; a
		// tag-less grouping wrapper (children, no [`Element`]) is spliced out, its
		// children hoisted into this flow so they lay out as direct siblings.
		query
			.tree
			.children_of(self.entity)
			.into_iter()
			.filter_map(move |child| query.unresolved_node(child).ok())
			.filter(|node| node.layout_style().display != Display::None)
	}

	/// In-flow child nodes: [`child_nodes`](Self::child_nodes) minus out-of-flow
	/// (absolute/fixed) children, which the flow layout must ignore so siblings
	/// lay out as if they are absent. The out-of-flow children are placed against
	/// their containing block in the positioning pass.
	pub(crate) fn flow_child_nodes<'a>(
		&'a self,
		query: &'a LayoutNodeQuery,
	) -> impl 'a + Iterator<Item = LayoutNode<'a>> {
		self.child_nodes(query)
			.filter(|node| !node.position_style().position.is_out_of_flow())
	}

	/// Whether this node has any renderable child nodes.
	pub(crate) fn has_child_nodes(&self, query: &LayoutNodeQuery) -> bool {
		self.child_nodes(query).next().is_some()
	}
}

/// Detects a *transparent grouping wrapper*: a node that groups children without
/// introducing a box of its own, so every traversal hoists its children into the
/// parent's flow rather than treating it as a nested box. This is the shape a
/// collected `Vec`/iterator child position lowers to (eg `{cells.collect()}`); a
/// `<div>`, an anonymous block, or a hand-styled box is *not* one.
///
/// Mirrors the HTML walker's tag-less transparency (it emits a tag only for an
/// [`Element`] yet recurses into children regardless): the primary signal is "no
/// [`Element`]". Charcell adds one box-establishing carve-out, since a tag-less
/// node *can* carry a hand-attached load-bearing style in tests and ad-hoc trees:
/// a non-default [`BoxStyle`] (border/padding/size) or a [`VisualStyle`]
/// background needs the node's own rect to paint, so such a node stays a box.
///
/// These two are the reliable signals after `resolve_styles`, which gives every
/// node a resolved style: it leaves a non-element's [`BoxStyle`] at the default
/// (the box model is element-only), and a non-element matches its nearest
/// element's rules, so it carries a `background` only when that element
/// declares one. A wrapper under such an element (a layout's `<slot>` under the
/// page body) therefore stays in the flow, laying its children out with the
/// element's container props (see `LayoutBox` in `resolve_styles`). The
/// resolved [`LayoutStyle`] is *not* a usable signal: a tag-less node resolves
/// its `display` from its nearest ancestor element, so a fragment under a
/// `display: grid` parent picks up `Grid` whether or not it is spliced.
#[derive(SystemParam)]
pub(crate) struct WrapperQuery<'w, 's> {
	wrappers: Query<
		'w,
		's,
		(
			Option<&'static Children>,
			Option<&'static Value>,
			Option<&'static BoxStyle>,
			Option<&'static VisualStyle>,
		),
		Without<Element>,
	>,
}

/// How a tag-less child resolves into its parent's flow.
pub(crate) enum FlowChild {
	/// A real node (an element, a text leaf, or a hand-styled box): lays out as
	/// itself.
	Keep,
	/// A transparent grouping wrapper: hoist its children into the parent's flow
	/// in its place (eg a collected `{cells.collect()}` position).
	Hoist,
	/// An empty placeholder with nothing to paint (eg an unfilled `{Option::None}`
	/// slot, a tag-less node with no children, value, or box): reserves no flow
	/// slot, so it never breaks an inline formatting context.
	Drop,
}

impl WrapperQuery<'_, '_> {
	/// How `entity` participates in its parent's flow: kept as itself, hoisted as a
	/// transparent wrapper, or dropped as an empty placeholder (see [`FlowChild`]).
	fn resolve_flow(&self, entity: Entity) -> FlowChild {
		// only a tag-less node can be transparent; an element always lays out as
		// itself.
		let Ok((children, value, box_style, visual)) =
			self.wrappers.get(entity)
		else {
			return FlowChild::Keep;
		};
		// a text leaf (a `Value` with no tag) paints, and a hand-styled box (a
		// non-default box model or a background) needs its own painted rect; both
		// stay as real nodes.
		let boxless = value.is_none()
			&& box_style.is_none_or(|style| *style == BoxStyle::default());
		let filled = visual.is_some_and(|style| style.background.is_some());
		match (boxless, children) {
			(false, _) => FlowChild::Keep,
			// a fill is its nearest element's, with nothing here to show it
			(true, None) => FlowChild::Drop,
			(true, Some(_)) if filled => FlowChild::Keep,
			(true, Some(_)) => FlowChild::Hoist,
		}
	}
}

/// The layout flow over [`RenderTreeQuery`]: a [`Portal`] holder is
/// replaced by the entity it renders in place, and a transparent grouping
/// wrapper is spliced out so its children lay out as its parent's.
///
/// Every phase (prepare, measure, layout, paint) walks the tree through this,
/// and [`LayoutNode::child_nodes`] reads the same flow, so the per-entity
/// rect map keys line up.
#[derive(SystemParam)]
pub(crate) struct LayoutTree<'w, 's> {
	tree: RenderTreeQuery<'w, 's>,
	// transparent grouping wrappers spliced out of the flow (see
	// [`WrapperQuery`]).
	wrappers: WrapperQuery<'w, 's>,
	// boxes painted as a picture, whose children are what it was drawn from,
	// or as what a subject gives, whose children stand in for it while it is
	// gone.
	pictures: Query<
		'w,
		's,
		(),
		Or<(
			With<KittyImage>,
			With<CellDrawing>,
			With<PixelFrame>,
			With<SubjectRef>,
		)>,
	>,
}

impl LayoutTree<'_, '_> {
	/// Resolved children of `entity`: holders replaced by their referents and
	/// tag-less grouping wrappers spliced out so their children are hoisted.
	/// A box painted as a picture has none, ie an `<svg>`'s shapes and text,
	/// nor has a view while its subject is here.
	fn children(&self, entity: Entity) -> impl Iterator<Item = Entity> + '_ {
		let mut out = Vec::new();
		if self.pictures.contains(entity) {
			return out.into_iter();
		}
		for child in self.tree.children(entity) {
			self.push_flow_entity(child, &mut out);
		}
		out.into_iter()
	}

	/// Push the resolved `child` into the flow, recursing through transparent
	/// wrappers so their children take their place and dropping empty
	/// placeholders.
	fn push_flow_entity(&self, child: Entity, out: &mut Vec<Entity>) {
		match self.wrappers.resolve_flow(child) {
			FlowChild::Keep => out.push(child),
			FlowChild::Hoist => {
				for grandchild in self.tree.children(child) {
					self.push_flow_entity(grandchild, out);
				}
			}
			FlowChild::Drop => {}
		}
	}

	/// Resolved direct children of `entity`, holders replaced by their referents.
	///
	/// Same ordering as [`LayoutNode::child_nodes`], so the per-entity rect
	/// and clip maps key consistently with paint.
	pub fn children_of(&self, entity: Entity) -> Vec<Entity> {
		self.children(entity).collect()
	}

	/// Pre-order traversal from `root`, inclusive.
	pub fn pre_order(&self, root: Entity) -> Vec<Entity> {
		let mut result = Vec::new();
		let mut stack = vec![self.tree.resolve(root)];
		while let Some(entity) = stack.pop() {
			result.push(entity);
			stack.extend(
				self.children(entity).collect::<Vec<_>>().into_iter().rev(),
			);
		}
		result
	}

	/// Post-order traversal from `root`, inclusive.
	pub fn post_order(&self, root: Entity) -> Vec<Entity> {
		let mut result = Vec::new();
		let mut stack = vec![(self.tree.resolve(root), false)];
		while let Some((entity, visited)) = stack.pop() {
			if visited {
				result.push(entity);
			} else {
				stack.push((entity, true));
				stack.extend(
					self.children(entity)
						.collect::<Vec<_>>()
						.into_iter()
						.rev()
						.map(|child| (child, false)),
				);
			}
		}
		result
	}

	/// Resolved descendants of `entity`, excluding `entity` itself.
	pub fn descendants(&self, entity: Entity) -> impl Iterator<Item = Entity> {
		self.pre_order(entity).into_iter().skip(1)
	}
}

/// System parameter shared by the layout and every surface's paint.
#[derive(SystemParam)]
pub(crate) struct LayoutNodeQuery<'w, 's> {
	nodes: Query<
		'w,
		's,
		(
			&'static IntrinsicSize,
			&'static LayoutRect,
			Option<&'static Element>,
			Option<&'static Value>,
			Option<&'static VisualStyle>,
			Option<&'static LayoutStyle>,
			Option<&'static BoxStyle>,
			Option<&'static Hyperlink>,
			Option<&'static Marker>,
			Option<&'static ScrollPosition>,
			Option<&'static PositionStyle>,
			Option<&'static ScrollbarStyle>,
			Option<&'static VisualTransition>,
			// what a replaced box is drawn from
			(
				Option<&'static KittyImage>,
				Option<&'static IntrinsicAspect>,
				Option<&'static CellDrawing>,
				Option<&'static PixelFrame>,
				Option<(&'static SubjectRef, Option<&'static CellGrid>)>,
			),
		),
	>,
	// what the subject of each view gives it, but for a view showing a grid
	// of its own
	subjects: Query<'w, 's, SubjectContent>,
	// the flow `child_nodes` reads, shared with every phase's traversal.
	tree: LayoutTree<'w, 's>,
	// the focused entity, so a control can paint its caret. Gated with [`Focus`]
	// itself: a build without a keyboard has nothing to focus.
	#[cfg(feature = "keyboard")]
	focused: Query<'w, 's, (), With<Focus>>,
	// what a number field shows while its value does not spell it
	#[cfg(feature = "keyboard")]
	drafts: Query<'w, 's, &'static NumberDraft>,
	cells: Query<'w, 's, (), With<CellEdit>>,
	carets: Query<'w, 's, &'static TextCaret>,
	elements: ElementQuery<'w, 's>,
}

impl LayoutNodeQuery<'_, '_> {
	/// The columns the table cell `entity` spans, one at least.
	pub fn colspan(&self, entity: Entity) -> u32 {
		self.elements
			.get(entity)
			.map(|element| element.colspan().max(1))
			.unwrap_or(1)
	}

	/// What `entity` is called where it cannot be shown: its `aria-label`,
	/// else its `title`.
	pub fn label(&self, entity: Entity) -> Option<String> {
		let element = self.elements.get(entity).ok()?;
		["aria-label", "title"]
			.into_iter()
			.map(|name| element.attribute_string(name))
			.find(|label| !label.is_empty())
	}

	/// Whether `entity` holds keyboard focus. Always false without the `keyboard`
	/// feature, which has no focus model to read.
	#[cfg(feature = "keyboard")]
	fn is_focused(&self, entity: Entity) -> bool {
		self.focused.contains(entity)
	}
	#[cfg(not(feature = "keyboard"))]
	fn is_focused(&self, _entity: Entity) -> bool { false }

	/// What `entity` shows of its `value`: the text typed over a number, else
	/// the value itself.
	#[cfg(feature = "keyboard")]
	fn shown<'a>(&'a self, entity: Entity, value: &'a Value) -> &'a Value {
		self.drafts
			.get(entity)
			.ok()
			.and_then(|draft| draft.over(value))
			.unwrap_or(value)
	}
	#[cfg(not(feature = "keyboard"))]
	fn shown<'a>(&'a self, _entity: Entity, value: &'a Value) -> &'a Value {
		value
	}

	/// Build a node for an entity that is already [`Portal`]-resolved,
	/// without following holders again.
	pub(crate) fn unresolved_node(
		&self,
		entity: Entity,
	) -> Result<LayoutNode<'_>> {
		let (
			intrinsic_size,
			layout_rect,
			element,
			value,
			visual,
			layout,
			box_style,
			hyperlink,
			marker,
			scroll,
			position,
			scrollbar,
			transition,
			(kitty, aspect, drawing, picture, subject),
		) = self.nodes.get(entity)?;
		// a text field a page drawn once shows, or one no update has reached
		// yet, holds its authored value until something edits it
		let value = value.or_else(|| {
			if element?.tag() != "input" || marker.is_some() {
				return None;
			}
			let view = self.elements.get(entity).ok()?;
			view.attribute("value").map(|attribute| attribute.value)
		});
		let hint = element
			.filter(|element| element.displays_value() && marker.is_none())
			.and_then(|_| self.elements.get(entity).ok())
			.and_then(|element| {
				["placeholder", "aria-label"]
					.into_iter()
					.map(|name| element.attribute_string(name))
					.find(|hint| !hint.is_empty())
			});
		Ok(LayoutNode {
			hint,
			intrinsic_size,
			layout_rect,
			entity,
			element,
			value: value.map(|value| self.shown(entity, value)),
			visual,
			layout,
			box_style,
			hyperlink,
			marker,
			scroll,
			position,
			scrollbar,
			transition,
			kitty,
			aspect,
			drawing,
			picture,
			subject: subject.and_then(|(subject, own)| {
				own.map(ViewContent::Cells).or_else(|| {
					self.subjects
						.get(subject.subject())
						.ok()
						.and_then(ViewContent::of)
				})
			}),
			focused: self.is_focused(entity),
			typing: self.cells.contains(entity),
			caret: self.carets.get(entity).ok(),
		})
	}
}
