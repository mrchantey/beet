use crate::prelude::*;
use crate::style::FlexBox;
use crate::style::LayoutStyle;
use crate::style::VisualStyle;
use crate::style::properties::BackgroundColor;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// An entity's computed style, the cascade's target agnostic output: what
/// every renderer reads, the charcell painter from the components a live
/// surface keeps and a document writer from a pure resolve.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ComputedStyle {
	/// Colors, text decoration, font and alignment.
	pub visual: VisualStyle,
	/// The box's display and flex or grid layout.
	pub layout: LayoutStyle,
	/// Margins, borders, padding and sizes; default for a non-element.
	pub box_style: BoxStyle,
	/// Positioning; default for a non-element.
	pub position: PositionStyle,
	/// Scrollbar colors and width; default for a non-element.
	pub scrollbar: ScrollbarStyle,
	/// Transition settings.
	pub transition: TransitionStyle,
}

/// The pure resolve: an entity's [`ComputedStyle`] from the tree, the
/// [`RuleSet`] and the media a [`CascadeMemo`] states, reading the world and
/// writing nothing, so a writer may resolve a tree for its file while the
/// same tree is on screen. [`resolve_styles`] is its caching driver for live
/// surfaces.
#[derive(SystemParam)]
pub struct CascadeQuery<'w, 's> {
	rules: RuleSetQuery<'w, 's>,
	// the box model (margin/border/padding/background) is element-level; text
	// and fragment nodes must not resolve their nearest ancestor's box and
	// re-paint it.
	elements: Query<'w, 's, (), With<Element>>,
	// a tag-less text node, the anonymous box a run of text lays out as
	texts: Query<'w, 's, (), (With<Value>, Without<Element>)>,
}

impl CascadeQuery<'_, '_> {
	/// The cascade this resolves through.
	pub fn rules(&self) -> &RuleSetQuery<'_, '_> { &self.rules }

	/// `entity`'s computed style for the media `memo` states, else the media
	/// of the surface it renders under.
	pub fn resolve(
		&self,
		entity: Entity,
		memo: &mut CascadeMemo,
	) -> Result<ComputedStyle> {
		let rules = &self.rules;
		let is_element = self.elements.contains(entity);
		// the box this node is, see `LayoutBox`
		let layout_box = match (is_element, self.texts.contains(entity)) {
			(true, _) => LayoutBox::Element,
			(false, true) => LayoutBox::Text,
			(false, false) => LayoutBox::Fragment,
		};
		ComputedStyle {
			visual: resolve_visual(rules, entity, memo)?,
			layout: resolve_layout(rules, entity, layout_box, memo)?,
			// element-level, so a text or fragment child does not inherit and
			// re-paint its ancestor element's border, background or position
			box_style: match is_element {
				true => resolve_box(rules, entity, memo)?,
				false => default(),
			},
			position: match is_element {
				true => resolve_position(rules, entity, memo)?,
				false => default(),
			},
			scrollbar: match is_element {
				true => resolve_scrollbar(rules, entity, memo)?,
				false => default(),
			},
			// every node, not just elements: a text leaf resolves through its
			// nearest element's rules, so it carries the same transition and
			// its inherited colors ease in step with the element
			transition: resolve_transition(rules, entity, memo)?,
		}
		.xok()
	}
}

/// Resolves the [`ComputedStyle`] of every changed tree a live surface shows
/// into the components it keeps, through [`CascadeQuery`], each written only
/// when it changed. A tree no surface shows, ie a page a server built for a
/// browser while somebody else is in a terminal, is resolved once one does.
pub(crate) fn resolve_styles(
	mut commands: Commands,
	cascade: CascadeQuery,
	mut changes: CascadeChanges,
	tree: RenderTreeQuery,
	surfaces: Query<(), With<SurfaceMetrics>>,
	mut styles: Query<(
		Option<&mut VisualStyle>,
		Option<&mut LayoutStyle>,
		Option<&mut BoxStyle>,
		Option<&mut PositionStyle>,
		Option<&mut ScrollbarStyle>,
	)>,
	mut transitions: Query<Option<&mut TransitionStyle>>,
) -> Result {
	let changed = changes.read();
	// within-pass cascade memo, keyed by `(entity, token)`. Resolving the page
	// touches ~30 properties per entity and inherited tokens re-walk ancestors;
	// without this the ancestor re-walk is O(n²). Fresh each run so no stale
	// value leaks across frames.
	let mut memo = CascadeMemo::default();

	// a node first seen is reached from the outermost above it never resolved,
	// ie the fragment or buffer host a page is spawned under
	let is_unresolved = |entity: &Entity| {
		styles
			.get(*entity)
			.is_ok_and(|(visual, ..)| visual.is_none())
	};
	let mut shown = HashMap::default();
	let mut queue = changed
		.nodes
		.iter()
		.filter(|node| {
			tree.is_within_any(
				**node,
				&|above| surfaces.contains(above),
				&mut shown,
			)
		})
		.map(|node| {
			tree.iter_ancestors_inclusive(*node)
				.skip(1)
				.take_while(is_unresolved)
				.last()
				.map(|entity| tree.resolve(entity))
				.unwrap_or(*node)
		})
		.filter(|entity| styles.contains(*entity))
		.collect::<Vec<_>>();
	// each node resolves once, whichever of those it is under
	let mut resolved = HashSet::<Entity>::default();
	while !queue.is_empty() {
		for entity in queue.drain(..).collect::<Vec<_>>() {
			if !resolved.insert(entity) {
				continue;
			}
			let computed = cascade.resolve(entity, &mut memo)?;
			let (visual, layout, box_style, position, scrollbar) =
				styles.get_mut(entity)?;
			match visual {
				Some(mut style) => {
					style.set_if_neq(computed.visual);
				}
				None => {
					commands.entity(entity).insert(computed.visual);
				}
			}
			match layout {
				Some(mut style) => {
					style.set_if_neq(computed.layout);
				}
				None => {
					commands.entity(entity).insert(computed.layout);
				}
			}
			match box_style {
				Some(mut style) => {
					style.set_if_neq(computed.box_style);
				}
				None => {
					commands.entity(entity).insert(computed.box_style);
				}
			}
			match position {
				Some(mut style) => {
					style.set_if_neq(computed.position);
				}
				None => {
					commands.entity(entity).insert(computed.position);
				}
			}
			match scrollbar {
				Some(mut style) => {
					style.set_if_neq(computed.scrollbar);
				}
				None => {
					commands.entity(entity).insert(computed.scrollbar);
				}
			}
			// attached only while the duration is nonzero, so the animation
			// system iterates transitioned nodes alone
			let transition = computed.transition;
			match transitions.get_mut(entity)? {
				Some(mut style) if transition.duration > Duration::ZERO => {
					style.set_if_neq(transition);
				}
				Some(_) => {
					commands
						.entity(entity)
						.remove::<(TransitionStyle, VisualTransition)>();
				}
				None if transition.duration > Duration::ZERO => {
					commands.entity(entity).insert(transition);
				}
				None => {}
			}

			// a `Portal` holder is replaced by the content it renders in place,
			// so transcluded content re-resolves under this (layout) cascade. An
			// unresolved holder (no `Portal` yet) has no content to cascade into.
			queue.extend(tree.children(entity));
		}
	}
	Ok(())
}

fn resolve_visual(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> Result<VisualStyle> {
	let foreground = query.resolve(entity, ForegroundColor, memo);
	let background = query.resolve(entity, BackgroundColor, memo);
	let decoration_color = query.resolve(entity, DecorationColor, memo);
	let decoration_line = query
		.resolve(entity, DecorationLineProp, memo)
		.unwrap_or_default();
	let decoration_style = query
		.resolve(entity, DecorationStyleProp, memo)
		.unwrap_or_default();
	let text_align = query
		.resolve(entity, TextAlignProp, memo)
		.unwrap_or_default();
	let font_weight = query
		.resolve(entity, FontWeightProp, memo)
		.unwrap_or_default();
	let font_style = query
		.resolve(entity, FontStyleProp, memo)
		.unwrap_or_default();
	// font-size drives charcell glyph scaling. MD3 sets it per-heading (`<h1>`..)
	// and on the `text-*` typography classes, so the standard cascade (own beats
	// inherited, class beats tag) resolves the effective size; absent, text is
	// 1em (normal single-cell glyphs).
	let font_size = query
		.resolve(entity, FontSize, memo)
		.unwrap_or(Length::Rem(1.0));
	let blink = query
		.resolve(entity, BlinkStyleProp, memo)
		.unwrap_or_default();
	let visibility = query
		.resolve(entity, VisibilityProp, memo)
		.unwrap_or_default();
	// `opacity` bakes into the resolved colors (the charcell approximation,
	// see [`VisualStyle::apply_opacity`]), so a transition eases the dim.
	let opacity = query.resolve(entity, OpacityProp, memo).unwrap_or(1.);

	let mut style = VisualStyle {
		foreground,
		background,
		decoration_color,
		decoration_line,
		decoration_style,
		font_weight,
		font_style,
		font_size,
		blink,
		visibility,
		text_align,
	};
	style.apply_opacity(opacity);
	style.xok()
}

/// The box a node's resolved [`LayoutStyle`] describes. A non-element matches
/// its nearest element's rules, yet it is an anonymous box rather than that
/// element, so only some of what it matches is its own.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LayoutBox {
	/// An element, every prop its own.
	Element,
	/// A tag-less text run: in a flex container an anonymous item (CSS
	/// `flex: 0 1 auto`), so it reads only its element's `display` and the
	/// inherited `white-space`, never the element's own sizing or overflow.
	Text,
	/// A tag-less node kept in the flow (eg a slot carrying its element's
	/// background): it lays its children out as its element would, so it reads
	/// the element's container props, but the element's own `flex-*`, `order`
	/// and `align-self` place the element in its parent's line, never a box
	/// inside it, so those stay initial.
	Fragment,
}

/// Resolve `entity`'s [`LayoutStyle`] as the `layout_box` it is.
fn resolve_layout(
	query: &RuleSetQuery,
	entity: Entity,
	layout_box: LayoutBox,
	memo: &mut CascadeMemo,
) -> Result<LayoutStyle> {
	let display = query.resolve(entity, DisplayProp, memo).unwrap_or_default();
	let white_space = query
		.resolve(entity, WhiteSpaceProp, memo)
		.unwrap_or_default();
	if layout_box == LayoutBox::Text {
		return LayoutStyle {
			display,
			white_space,
			..default()
		}
		.xok();
	}
	let flex_grow = query
		.resolve(entity, FlexGrowProp, memo)
		.unwrap_or(LayoutStyle::DEFAULT.flex_grow);
	let flex_shrink = query
		.resolve(entity, FlexShrinkProp, memo)
		.unwrap_or(LayoutStyle::DEFAULT.flex_shrink);
	let flex_basis = query.resolve(entity, FlexBasisProp, memo);
	let flex_order = query
		.resolve(entity, FlexOrderProp, memo)
		.unwrap_or_default();
	let align_self = query
		.resolve(entity, AlignSelfProp, memo)
		.unwrap_or_default();
	let justify_self = query
		.resolve(entity, JustifySelfProp, memo)
		.unwrap_or_default();
	let direction = query
		.resolve(entity, FlexDirectionProp, memo)
		.unwrap_or_default();
	let wrap = query
		.resolve(entity, FlexWrapProp, memo)
		.unwrap_or_default();
	let justify_content = query
		.resolve(entity, JustifyContentProp, memo)
		.unwrap_or_default();
	let align_items = query
		.resolve(entity, AlignItemsProp, memo)
		.unwrap_or_default();
	let align_content = query
		.resolve(entity, AlignContentProp, memo)
		.unwrap_or_default();
	// gaps stay as `Length` here (the resolution-independent value): each renderer
	// converts at layout time, where the real viewport is known, through
	// `SurfaceContext::gap`.
	let row_gap = query.resolve(entity, RowGapProp, memo).unwrap_or_default();
	let column_gap = query
		.resolve(entity, ColumnGapProp, memo)
		.unwrap_or_default();
	let overflow_x = query
		.resolve(entity, OverflowXProp, memo)
		.unwrap_or_default();
	let overflow_y = query
		.resolve(entity, OverflowYProp, memo)
		.unwrap_or_default();
	let grid = GridTracks {
		columns: query
			.resolve(entity, GridTemplateColumnsProp, memo)
			.unwrap_or_default(),
		rows: query
			.resolve(entity, GridAutoRowsProp, memo)
			.unwrap_or_default(),
	};
	LayoutStyle {
		display,
		white_space,
		flex_box: FlexBox {
			direction,
			wrap,
			justify_content,
			align_items,
			align_content,
			row_gap,
			column_gap,
		},
		grid,
		flex_grow,
		flex_shrink,
		flex_basis,
		flex_order,
		align_self,
		justify_self,
		overflow_x,
		overflow_y,
	}
	.xmap(|layout| match layout_box {
		LayoutBox::Fragment => LayoutStyle {
			flex_grow: LayoutStyle::DEFAULT.flex_grow,
			flex_shrink: LayoutStyle::DEFAULT.flex_shrink,
			flex_basis: None,
			flex_order: LayoutStyle::DEFAULT.flex_order,
			align_self: AlignSelf::Auto,
			justify_self: AlignSelf::Auto,
			..layout
		},
		_ => layout,
	})
	.xok()
}

fn resolve_position(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> Result<PositionStyle> {
	let position = query
		.resolve(entity, PositionProp, memo)
		.unwrap_or_default();
	// each inset is `auto` (None) unless a rule sets it.
	PositionStyle {
		position,
		inset: [
			query.resolve(entity, InsetTop, memo),
			query.resolve(entity, InsetRight, memo),
			query.resolve(entity, InsetBottom, memo),
			query.resolve(entity, InsetLeft, memo),
		],
		z_index: query.resolve(entity, ZIndexProp, memo),
		try_fallbacks: query
			.resolve(entity, PositionTryProp, memo)
			.unwrap_or_default(),
	}
	.xok()
}

fn resolve_scrollbar(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> Result<ScrollbarStyle> {
	let width = query
		.resolve(entity, ScrollbarWidthProp, memo)
		.unwrap_or_default();
	// scrollbar-color sets both thumb and track; absent leaves renderer defaults.
	let color = query.resolve(entity, ScrollbarColorProp, memo);
	ScrollbarStyle {
		thumb: color.map(|c| c.thumb),
		track: color.map(|c| c.track),
		width,
	}
	.xok()
}

fn resolve_transition(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> Result<TransitionStyle> {
	let default = TransitionStyle::default();
	TransitionStyle {
		duration: query
			.resolve(entity, TransitionDurationProp, memo)
			.unwrap_or(default.duration),
		ease: query
			.resolve(entity, TransitionEaseProp, memo)
			.unwrap_or(default.ease),
	}
	.xok()
}

fn resolve_box(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> Result<BoxStyle> {
	let padding = query.resolve(entity, Padding, memo).unwrap_or_default();
	let margin = query.resolve(entity, MarginProp, memo).unwrap_or_default();
	let border_color = query.resolve(entity, BorderColorProp, memo);
	// per-side border widths fall back to the uniform `border-width`, so a rule
	// can reserve a single edge (eg `border-right`) or a full box.
	let uniform = query.resolve(entity, BorderWidth, memo);
	let resolve_side =
		|width: Option<Length>| width.or(uniform).unwrap_or(Length::DEFAULT);
	BoxStyle {
		border_left: border_color,
		border_right: border_color,
		border_top: border_color,
		border_bottom: border_color,
		border: Spacing {
			top: resolve_side(query.resolve(entity, BorderTopWidth, memo)),
			right: resolve_side(query.resolve(entity, BorderRightWidth, memo)),
			bottom: resolve_side(query.resolve(
				entity,
				BorderBottomWidth,
				memo,
			)),
			left: resolve_side(query.resolve(entity, BorderLeftWidth, memo)),
		},
		margin,
		padding,
		width: query.resolve(entity, Width, memo),
		min_width: query.resolve(entity, MinWidth, memo),
		max_width: query.resolve(entity, MaxWidth, memo),
		height: query.resolve(entity, Height, memo),
		min_height: query.resolve(entity, MinHeight, memo),
		max_height: query.resolve(entity, MaxHeight, memo),
		radius: resolve_radius(query, entity, memo),
		outline: OutlineStyle {
			width: query
				.resolve(entity, OutlineWidth, memo)
				.unwrap_or_default(),
			color: query.resolve(entity, OutlineColorProp, memo),
			offset: query
				.resolve(entity, OutlineOffset, memo)
				.unwrap_or_default(),
		},
	}
	.xok()
}

/// The corner radii of `entity`'s [`Shape`], its corner token resolved to the
/// length it names, sharp where no rule shapes it.
fn resolve_radius(
	query: &RuleSetQuery,
	entity: Entity,
	memo: &mut CascadeMemo,
) -> CornerRadii {
	query
		.resolve(entity, ShapeProps, memo)
		.and_then(|shape| {
			query
				.resolve_untyped(entity, &shape.corner, memo)?
				.into_serde::<Length>()
				.ok()
				.map(|corner| CornerRadii::new(corner, &shape.edge))
		})
		.unwrap_or_default()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::MaterialStylePlugin;
	use crate::style::*;
	use beet_core::prelude::*;

	/// The page of a tree in `scheme`, resolved live on a terminal's buffer.
	fn page(world: &mut World, scheme: ColorScheme) -> Entity {
		world
			.spawn((
				rsx! { <div/> },
				Classes::new([classes::PAGE]),
				scheme,
				FlexBuffer::new(40),
			))
			.id()
	}

	/// A pure resolve stating the light scheme over a dark tree answers the
	/// light tree's tones, and leaves the dark tree's components as they were.
	#[beet_core::test]
	fn pure_resolve_states_its_scheme() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let dark = page(&mut world, ColorScheme::Dark);
		let light = page(&mut world, ColorScheme::Light);
		world.run_schedule(PostParseTree);
		let live = |world: &World, entity: Entity| {
			world.entity(entity).get::<VisualStyle>().unwrap().clone()
		};
		let (dark_live, light_live) = (live(&world, dark), live(&world, light));
		(dark_live.foreground != light_live.foreground).xpect_true();
		world
			.with_state::<CascadeQuery, _>(|cascade| {
				cascade
					.resolve(
						dark,
						&mut CascadeMemo::for_media(
							MediaContext::new(Medium::Screen)
								.with_scheme(ColorScheme::Light),
						),
					)
					.unwrap()
					.visual
					.foreground
			})
			.xpect_eq(light_live.foreground);
		live(&world, dark).xpect_eq(dark_live);
	}

	/// An element's state moving resolves it and what is under it, and nothing
	/// beside or above it, which a mark left on each tells.
	#[beet_core::test]
	fn a_focused_button_restyles_no_page() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let page = page(&mut world, ColorScheme::Light);
		let spawn = |world: &mut World, parent: Entity| {
			world.spawn((rsx! { <button/> }, ChildOf(parent))).id()
		};
		let button = spawn(&mut world, page);
		let within = spawn(&mut world, button);
		let beside = spawn(&mut world, page);
		world.run_schedule(PostParseTree);
		let all = [page, button, within, beside];
		for entity in all {
			let mut layout = world.get_mut::<LayoutStyle>(entity).unwrap();
			layout.flex_grow = 7.0;
		}
		world
			.entity_mut(button)
			.insert(ElementStateMap::with(ElementState::Focused));
		// a pointer over the button is over its page, which no rule reads
		world
			.entity_mut(page)
			.insert(ElementStateMap::with(ElementState::Hovered));
		world.run_schedule(PostParseTree);
		all.map(|entity| {
			world.get::<LayoutStyle>(entity).unwrap().flex_grow == 7.0
		})
		.xpect_eq([true, false, false, true]);
	}

	/// A node first seen under a tree already resolved is resolved with no
	/// other change, a text node too, as is one moved to another parent.
	#[beet_core::test]
	fn a_placed_node_resolves() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let light = page(&mut world, ColorScheme::Light);
		let dark = page(&mut world, ColorScheme::Dark);
		world.run_schedule(PostParseTree);
		let text = world.spawn((Value::from("hi"), ChildOf(light))).id();
		world.run_schedule(PostParseTree);
		let foreground = |world: &World, entity: Entity| {
			world.get::<VisualStyle>(entity).unwrap().foreground
		};
		foreground(&world, text).xpect_eq(foreground(&world, light));
		world.entity_mut(text).insert(ChildOf(dark));
		world.run_schedule(PostParseTree);
		foreground(&world, text).xpect_eq(foreground(&world, dark));
	}

	/// A scope's theme changed after its page resolved recolors the page,
	/// ie a user's patch reset, though no node of the page changed.
	#[beet_core::test]
	fn a_retoned_scope_recolors_its_page() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let page = page(&mut world, ColorScheme::Light);
		world.run_schedule(PostParseTree);
		let background = |world: &World| {
			world.entity(page).get::<VisualStyle>().unwrap().background
		};
		let authored = background(&world);
		world.global_mut().get_mut::<Theme>().unwrap().color =
			Color::srgb(0., 0., 1.);
		world.run_schedule(PostParseTree);
		(background(&world) != authored).xpect_true();
	}

	/// The cascade never runs on the web: a world painting no charcell
	/// buffer, a page served as html or painted to the DOM, resolves no
	/// style of its own, the browser cascading the stylesheet the server
	/// baked, while a terminal's tree resolves. Another page built beside that
	/// terminal resolves once the terminal shows it, through any of its
	/// holders, and not before.
	#[beet_core::test]
	fn the_cascade_runs_only_under_a_charcell_surface() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let web = world
			.spawn((rsx! { <div/> }, Classes::new([classes::PAGE])))
			.id();
		world.run_schedule(PostParseTree);
		world.entity(web).contains::<VisualStyle>().xpect_false();
		let terminal = page(&mut world, ColorScheme::Light);
		world.run_schedule(PostParseTree);
		world
			.entity(terminal)
			.contains::<VisualStyle>()
			.xpect_true();
		world.entity(web).contains::<VisualStyle>().xpect_false();
		let within = world.spawn((rsx! { <p/> }, ChildOf(web))).id();
		world.spawn((Element::new("main"), Portal::new(web)));
		world.run_schedule(PostParseTree);
		world.entity(within).contains::<VisualStyle>().xpect_false();
		world.spawn((ChildOf(terminal), Portal::new(web)));
		world.run_schedule(PostParseTree);
		for shown in [web, within] {
			world.entity(shown).contains::<VisualStyle>().xpect_true();
		}
	}

	/// A tweened typed inline token re-resolves its own element alone: a
	/// rule added since, which no resolve watches, reaches it and not its
	/// sibling.
	#[beet_core::test]
	fn a_tweened_field_re_resolves_its_element_alone() {
		let mut world = StylePlugin.into_world();
		world.spawn((
			rsx! { <div><p>"a"</p><p>"b"</p></div> },
			FlexBuffer::new(40),
		));
		let paragraphs = world
			.query::<(Entity, &Element)>()
			.iter(&world)
			.filter(|(_, element)| element.tag() == "p")
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		let (tweened, sibling) = (paragraphs[0], paragraphs[1]);
		world.entity_mut(tweened).insert(Opacity(1.));
		world.run_schedule(PostParseTree);
		let visual = |world: &World, entity: Entity| {
			world.entity(entity).get::<VisualStyle>().unwrap().clone()
		};
		// a sentinel on each, which a re-resolve overwrites
		let mut sentinel = visual(&world, sibling);
		sentinel.foreground = Some(Color::srgb(0., 1., 0.));
		for paragraph in [tweened, sibling] {
			*world.get_mut::<VisualStyle>(paragraph).unwrap() =
				sentinel.clone();
		}
		world.get_mut::<Opacity>(tweened).unwrap().0 = 0.5;
		world.run_schedule(PostParseTree);
		visual(&world, tweened).xpect_not_eq(sentinel.clone());
		visual(&world, sibling).xpect_eq(sentinel);
	}

	/// A rule declared after its elements first resolved restyles them, on
	/// a terminal as on the web.
	#[beet_core::test]
	fn a_rule_declared_late_restyles() {
		let mut world = StylePlugin.into_world();
		world.spawn((rsx! { <div><p>"words"</p></div> }, FlexBuffer::new(40)));
		let paragraph = world
			.query::<(Entity, &Element)>()
			.iter(&world)
			.find(|(_, element)| element.tag() == "p")
			.unwrap()
			.0;
		world.run_schedule(PostParseTree);
		let red = Color::srgb(1., 0., 0.);
		world
			.entity(paragraph)
			.get::<VisualStyle>()
			.unwrap()
			.foreground
			.xpect_not_eq(Some(red));
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(
				Rule::tag("p")
					.with_value(style::properties::ForegroundColor, red),
			);
		world.run_schedule(PostParseTree);
		world
			.entity(paragraph)
			.get::<VisualStyle>()
			.unwrap()
			.foreground
			.xpect_eq(Some(red));
	}

	/// An attribute added after its element first resolved re-resolves it,
	/// so an attribute selector applies, ie `[hidden]` in the terminal.
	#[beet_core::test]
	fn resolves_an_added_attribute() {
		let mut world = StylePlugin.into_world();
		world.spawn((rsx! { <div><p>"words"</p></div> }, FlexBuffer::new(40)));
		let paragraph = world
			.query::<(Entity, &Element)>()
			.iter(&world)
			.find(|(_, element)| element.tag() == "p")
			.unwrap()
			.0;
		world.run_schedule(PostParseTree);
		let display = |world: &World| {
			world
				.entity(paragraph)
				.get::<LayoutStyle>()
				.unwrap()
				.display
		};
		(display(&world) == Display::None).xpect_false();
		world.spawn((
			AttributeOf::new(paragraph),
			Attribute::new("hidden"),
			Value::Null,
		));
		world.run_schedule(PostParseTree);
		(display(&world) == Display::None).xpect_true();
		// and one removed re-resolves it too
		ElementWorldMut::new(world.entity_mut(paragraph))
			.remove_attribute("hidden");
		world.run_schedule(PostParseTree);
		(display(&world) == Display::None).xpect_false();
	}

	/// A new value of an attribute a rule reads re-resolves its element, ie
	/// `[type="checkbox"]`, written in place.
	#[beet_core::test]
	fn resolves_a_changed_attribute_value() {
		let mut world = StylePlugin.into_world();
		world.spawn((
			rsx! { <div><input type="text"/></div> },
			FlexBuffer::new(40),
		));
		let input = world
			.query::<(Entity, &Element)>()
			.iter(&world)
			.find(|(_, element)| element.tag() == "input")
			.unwrap()
			.0;
		world.run_schedule(PostParseTree);
		let display = |world: &World| {
			world.entity(input).get::<LayoutStyle>().unwrap().display
		};
		let before = display(&world);
		(before == Display::Inline).xpect_false();
		ElementWorldMut::new(world.entity_mut(input))
			.set_attribute("type", "checkbox");
		world.run_schedule(PostParseTree);
		(display(&world) == Display::Inline).xpect_true();
	}
}
