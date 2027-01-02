//! The pixel surface end to end: a tree laid out in pixels, painted as a
//! png, damaged only where it changed, hit by the inline text under a point,
//! drawing svg as resvg does and rendered as a document.
use super::paint_pixels;
use crate::prelude::*;
use crate::render::layout::layout_nodes;
use crate::render::layout::measure_nodes;
use crate::render::layout::surfaces_changed;
use crate::style::material::MaterialStylePlugin;
use crate::style::material::classes;
use crate::style::material::geometry;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::ecs::relationship::Relationship;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::math::UVec2;

/// A world painting pixel surfaces in the material theme, `rules` added.
fn world(rules: Vec<Rule>) -> World {
	let mut world = (PixelPlugin, MaterialStylePlugin::default()).into_world();
	world
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules(rules);
	world
}

/// `bundle` on a `size` page of pixels, painted.
fn paint(world: &mut World, size: UVec2, bundle: impl Bundle) -> Entity {
	let root = world
		.spawn((
			PixelBuffer::new(size, PixelFormat::Rgb888),
			Classes::new([classes::PAGE]),
		))
		.with_child(bundle)
		.id();
	world.run_schedule(PostParseTree);
	root
}

/// The surface rooted at `root` as a picture.
fn raster(world: &World, root: Entity) -> Raster {
	let buffer = world.get::<PixelBuffer>(root).unwrap();
	Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
}

/// Each run of text painted, in paint order.
fn painted_texts(world: &World, root: Entity) -> Vec<String> {
	world
		.get::<PixelBuffer>(root)
		.unwrap()
		.display_list()
		.unwrap()
		.paints()
		.filter_map(|paint| match &paint.primitive {
			Primitive::Glyphs { text, .. } => Some(text.trim().to_string()),
			_ => None,
		})
		.collect()
}

/// The text node holding `text`.
fn text_node(world: &mut World, text: &str) -> Entity {
	world
		.query::<(Entity, &Value)>()
		.iter(world)
		.find(|(_, value)| value.to_string() == text)
		.map(|(entity, _)| entity)
		.unwrap()
}

/// The first element of `tag`.
fn tagged(world: &mut World, tag: &str) -> Entity {
	world
		.query::<(Entity, &Element)>()
		.iter(world)
		.find(|(_, element)| element.tag() == tag)
		.map(|(entity, _)| entity)
		.unwrap()
}

/// Text sets in the face's 10 by 20 cells, so a run is ten pixels a
/// character and a line twenty tall.
#[beet_core::test]
fn text_measures_in_the_bitmap_face() {
	let mut world = world(vec![]);
	paint(&mut world, UVec2::new(200, 100), rsx! { <p>"Hello"</p> });
	let text = text_node(&mut world, "Hello");
	world
		.get::<IntrinsicSize>(text)
		.unwrap()
		.0
		.xpect_eq(UVec2::new(50, 20));
}

#[beet_core::test]
fn paints_a_page() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(240, 200), rsx! {
		<main>
			<h1>"Beet"</h1>
			<p>"A page on a "<a href="/panel">"panel"</a>"."</p>
			<button class="btn-filled">"Press"</button>
		</main>
	});
	raster(&world, root).xpect_file_snapshot_as("page");
}

/// The shape an `<svg>` draws sits beneath the button laid out after it.
#[beet_core::test]
fn paints_a_button_with_a_shape_beneath_it() {
	let mut world = world(vec![
		Rule::class("icon")
			.with_value(Width, Length::Px(64.))
			.with_value(Height, Length::Px(64.)),
	]);
	let root = paint(&mut world, UVec2::new(160, 120), rsx! {
		<div>
			<button class="btn-outlined">"Go"</button>
			<svg class="icon" viewBox="0 0 10 10">
				<circle cx="5" cy="5" r="4" fill="#006C4F"/>
				<path d="M2 8 L5 2 L8 8 Z" fill="none" stroke="#FFFFFF" stroke-width="0.8"/>
			</svg>
		</div>
	});
	raster(&world, root).xpect_file_snapshot_as("button-and-shape");
}

/// Each case of the box model: spacing, a border whole or by side, and
/// rounded corners filled and outlined.
#[beet_core::test]
fn paints_each_box_model_case() {
	let fill = Color::srgb(0.9, 0.6, 0.2);
	let line = Color::srgb(0.1, 0.3, 0.8);
	let cases: Vec<(&str, Rule)> = vec![
		(
			"padding",
			Rule::class("case")
				.with_value(BackgroundColor, fill)
				.with_value(Padding, Spacing::all(Length::Px(12.))),
		),
		(
			"margin",
			Rule::class("case")
				.with_value(BackgroundColor, fill)
				.with_value(MarginProp, Spacing::all(Length::Px(12.))),
		),
		(
			"border",
			Rule::class("case")
				.with_value(BorderWidth, Length::Px(3.))
				.with_value(BorderColorProp, line)
				.with_value(Padding, Spacing::all(Length::Px(4.))),
		),
		(
			"border-side",
			Rule::class("case")
				.with_value(BorderLeftWidth, Length::Px(6.))
				.with_value(BorderColorProp, line),
		),
		(
			"rounded",
			Rule::class("case")
				.with_value(BackgroundColor, fill)
				.with_value(Padding, Spacing::all(Length::Px(8.)))
				.with_token(ShapeProps, geometry::ShapeLarge)
				.unwrap(),
		),
		(
			"rounded-border",
			Rule::class("case")
				.with_value(BorderWidth, Length::Px(2.))
				.with_value(BorderColorProp, line)
				.with_value(Padding, Spacing::all(Length::Px(8.)))
				.with_token(ShapeProps, geometry::ShapeLarge)
				.unwrap(),
		),
	];
	for (name, rule) in cases {
		let mut world = world(vec![rule]);
		let root = paint(&mut world, UVec2::new(120, 64), rsx! {
			<div class="case">"Box"</div>
		});
		raster(&world, root).xpect_file_snapshot_as(&format!("box-{name}"));
	}
}

/// Focus rings a button clear of its box, which it neither moves nor grows.
#[beet_core::test]
fn a_focus_ring_never_moves_its_box() {
	let mut world = world(vec![
		Rule::class("frame").with_value(Padding, Spacing::all(Length::Px(8.))),
	]);
	let root = paint(&mut world, UVec2::new(120, 64), rsx! {
		<div class="frame">
			<button class="btn-filled">"Go"</button>
		</div>
	});
	let button = world
		.query::<(Entity, &Element)>()
		.iter(&world)
		.find(|(_, element)| element.tag() == "button")
		.map(|(entity, _)| entity)
		.unwrap();
	let rect = |world: &World| world.get::<LayoutRect>(button).unwrap().0;
	let (at_rest, plain) = (rect(&world), raster(&world, root));
	world
		.entity_mut(button)
		.insert(ElementStateMap::with(ElementState::Focused));
	world.run_schedule(PostParseTree);
	rect(&world).xpect_eq(at_rest);
	let ringed = raster(&world, root);
	(ringed != plain).xpect_true();
	ringed.xpect_file_snapshot_as("focus-ring");
}

/// A changed label repaints its own rectangle and nothing else.
#[beet_core::test]
fn a_changed_label_damages_only_its_rectangle() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(200, 120), rsx! {
		<div>
			<h2>"Count"</h2>
			<p>"7"</p>
			<p>"below"</p>
		</div>
	});
	let surface = IRect::new(0, 0, 200, 120);
	world
		.get_mut::<PixelBuffer>(root)
		.unwrap()
		.take_damage()
		.xpect_eq(vec![surface]);
	let label = text_node(&mut world, "7");
	world.entity_mut(label).insert(Value::str("8"));
	world.run_schedule(PostParseTree);
	let rect = world.get::<LayoutRect>(label).unwrap().0;
	let damage = world.get_mut::<PixelBuffer>(root).unwrap().take_damage();
	damage.is_empty().xpect_false();
	damage
		.iter()
		.all(|region| region.union(rect) == rect)
		.xpect_true();
}

#[beet_core::test]
fn a_changed_word_damages_none_of_its_paragraph() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(100, 120), rsx! {
		<p>"clicked " "7" " times, and counting"</p>
	});
	world.get_mut::<PixelBuffer>(root).unwrap().take_damage();
	let word = text_node(&mut world, "7");
	world.entity_mut(word).insert(Value::str("8"));
	world.run_schedule(PostParseTree);
	let drawn = world
		.query::<&InlineRects>()
		.iter(&world)
		.flat_map(|spans| spans.0.clone())
		.filter(|(span, _)| *span == word)
		.map(|(_, rect)| rect)
		.collect::<Vec<_>>();
	drawn.len().xpect_eq(1);
	world
		.get_mut::<PixelBuffer>(root)
		.unwrap()
		.take_damage()
		.xpect_eq(drawn);
}

/// A page of everything a decoration, a transition or the layout writes to.
fn busy_page(world: &mut World) -> Entity {
	paint(world, UVec2::new(300, 1000), rsx! {
		<main>
			<p>"go to "<a href="/beet">"beet"</a></p>
			<button class="btn-filled">"Press"</button>
			<ul><li>"one"</li><li>"two"</li></ul>
			<hr/>
			<details><summary>"More"</summary><p>"body"</p></details>
			<table class="table-vertical-borders">
				<tr><td>"a"</td><td>"b"</td></tr>
			</table>
			<input type="checkbox"/>
			<input value="seed"/>
			<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>
		</main>
	})
}

/// Whether a surface moved since this was last asked.
fn moved(world: &mut World) -> bool {
	world.run_system_cached(surfaces_changed).unwrap()
}

/// A page nothing changes settles, so its frames lay out and paint nothing.
#[beet_core::test]
fn a_still_page_settles() {
	let mut world = world(vec![]);
	busy_page(&mut world);
	// the first frames write what they resolved, the last of it seen after
	for _ in 0..4 {
		world.run_schedule(PostParseTree);
	}
	moved(&mut world);
	world.run_schedule(PostParseTree);
	moved(&mut world).xpect_false();
}

/// Each kind of change reaches the surface on its own frame, leaving nothing
/// for a layout and paint run regardless to find.
#[beet_core::test]
fn every_change_reaches_a_still_page() {
	/// The field holding the number.
	#[cfg(feature = "keyboard")]
	fn number(world: &mut World) -> Entity {
		world
			.query::<(Entity, &Value)>()
			.iter(world)
			.find(|(_, value)| **value == Value::Int(52))
			.map(|(entity, _)| entity)
			.unwrap()
	}
	/// The one authored `value` attribute, and the field it is on.
	fn authored_value(world: &mut World) -> (Entity, Entity) {
		world
			.query::<(Entity, &Attribute, &AttributeOf)>()
			.iter(world)
			.find(|(_, attribute, _)| attribute.as_str() == "value")
			.map(|(entity, _, field)| (entity, field.get()))
			.unwrap()
	}
	#[allow(unused_mut)]
	let mut changes: Vec<(&str, fn(&mut World, Entity))> = vec![
		("text", |world, _| {
			let text = text_node(world, "one");
			world.entity_mut(text).insert(Value::str("changed"));
		}),
		("class", |world, _| {
			let list = tagged(world, "ul");
			world.entity_mut(list).insert(Classes::new(["tinted"]));
		}),
		("state", |world, _| {
			let button = tagged(world, "button");
			world
				.entity_mut(button)
				.insert(ElementStateMap::with(ElementState::Focused));
		}),
		("rules", |world, _| {
			world.global_mut().get_or_init::<RuleSet>().extend_rules([
				Rule::new()
					.with_selector(Selector::tag("p"))
					.with_value(BackgroundColor, Color::srgb(0.9, 0.1, 0.1)),
			]);
		}),
		("attribute", |world, _| {
			let details = tagged(world, "details");
			world.spawn((
				AttributeOf::new(details),
				Attribute::new("open"),
				Value::Null,
			));
		}),
		("child", |world, _| {
			let main = tagged(world, "main");
			world.entity_mut(main).with_child(rsx! { <p>"added"</p> });
		}),
		("despawn", |world, _| {
			let button = tagged(world, "button");
			world.entity_mut(button).despawn();
		}),
		("hidden", |world, _| {
			let list = tagged(world, "ul");
			world.entity_mut(list).insert(NotRendered);
		}),
		("shown", |world, _| {
			let list = tagged(world, "ul");
			world.entity_mut(list).remove::<NotRendered>();
		}),
		("resize", |world, root| {
			world
				.get_mut::<PixelBuffer>(root)
				.unwrap()
				.resize(UVec2::new(240, 1000));
		}),
		("authored value", |world, _| {
			let (attribute, _) = authored_value(world);
			world.entity_mut(attribute).insert(Value::str("grown"));
		}),
		("typed value", |world, _| {
			let (_, field) = authored_value(world);
			world.entity_mut(field).insert(Value::str("typed"));
		}),
		("scroll container", |world, _| {
			let list = tagged(world, "ul");
			world
				.entity_mut(list)
				.insert(Classes::new(["tinted", "scroller"]));
		}),
		("scrolled", |world, _| {
			let list = tagged(world, "ul");
			world.entity_mut(list).insert(ScrollPosition {
				offset: IVec2::new(0, 10),
				..default()
			});
		}),
		("scrolled padding", |world, _| {
			let list = tagged(world, "ul");
			world
				.entity_mut(list)
				.insert(Classes::new(["tinted", "scroller", "padded"]));
		}),
		("scale", |world, root| {
			world.entity_mut(root).insert(PixelBuffer::metrics(2.));
		}),
		("picture", |world, _| {
			let details = tagged(world, "details");
			world
				.entity_mut(details)
				.insert(PixelFrame::filled(UVec2::splat(20), [
					200, 30, 30, 255,
				]));
		}),
		("frame", |world, _| {
			let details = tagged(world, "details");
			world
				.get_mut::<PixelFrame>(details)
				.unwrap()
				.copy_from(URect::new(0, 0, 1, 1), &[30, 30, 200, 255])
				.unwrap();
		}),
		("no picture", |world, _| {
			let details = tagged(world, "details");
			world.entity_mut(details).remove::<PixelFrame>();
		}),
		("subject", |world, _| {
			let details = tagged(world, "details");
			let mut grid = CellGrid::new(UVec2::new(4, 2));
			grid.set_cursor(Some(UVec2::ZERO));
			let subject = world.spawn(grid).id();
			world
				.entity_mut(details)
				.insert(<SubjectRef as Relationship>::from(subject));
		}),
		("cursor", |world, _| {
			let details = tagged(world, "details");
			let subject = world.get::<SubjectRef>(details).unwrap().subject();
			world
				.get_mut::<CellGrid>(subject)
				.unwrap()
				.set_cursor(Some(UVec2::X));
		}),
		("a view's own grid", |world, _| {
			let details = tagged(world, "details");
			world.entity_mut(details).insert(
				CellGrid::new(UVec2::new(4, 2))
					.with_cursor(Some(UVec2::new(3, 1))),
			);
		}),
		("selection", |world, _| {
			let details = tagged(world, "details");
			let mut grid = world.get_mut::<CellGrid>(details).unwrap();
			*grid = grid.clone().with_selection(Some((UVec2::ZERO, UVec2::X)));
		}),
		("its subject's grid again", |world, _| {
			let details = tagged(world, "details");
			world.entity_mut(details).remove::<CellGrid>();
		}),
		("no subject", |world, _| {
			let details = tagged(world, "details");
			world.entity_mut(details).remove::<SubjectRef>();
		}),
	];
	#[cfg(feature = "keyboard")]
	changes.extend::<[(&str, fn(&mut World, Entity)); 6]>([
		("number", |world, _| {
			let main = tagged(world, "main");
			world
				.entity_mut(main)
				.with_child((Element::new("input"), Value::Int(52)));
		}),
		("draft", |world, _| {
			let (_, draft) =
				NumberDraft::edit(&Value::Int(52), None, String::clear)
					.unwrap();
			let field = number(world);
			world.entity_mut(field).insert(draft.unwrap());
		}),
		("no draft", |world, _| {
			let field = number(world);
			world.entity_mut(field).remove::<NumberDraft>();
		}),
		("focus", |world, _| {
			let field = number(world);
			world.entity_mut(field).insert(Focus);
		}),
		("caret", |world, _| {
			let field = number(world);
			world.entity_mut(field).insert(TextCaret::new("52", 1));
		}),
		("no caret", |world, _| {
			let field = number(world);
			world.entity_mut(field).remove::<TextCaret>();
		}),
	]);
	let mut world = world(vec![
		Rule::class("tinted")
			.with_value(BackgroundColor, Color::srgb(0.2, 0.4, 0.9)),
		Rule::class("scroller")
			.with_value(Height, Length::Px(30.))
			.with_value(OverflowYProp, Overflow::Scroll),
		Rule::class("padded").with_value(Padding, Spacing::all(Length::Px(8.))),
	]);
	let root = busy_page(&mut world);
	let painted = |world: &World| {
		world.get::<PixelBuffer>(root).unwrap().bytes().to_vec()
	};
	for (name, change) in changes {
		for _ in 0..4 {
			world.run_schedule(PostParseTree);
		}
		let still = painted(&world);
		change(&mut world, root);
		world.run_schedule(PostParseTree);
		let gated = painted(&world);
		(name, gated != still).xpect_eq((name, true));
		// the same passes, run whatever moved
		world.run_system_cached::<(), _, _>(measure_nodes).unwrap();
		world.run_system_cached::<(), _, _>(layout_nodes).unwrap();
		world.run_system_cached::<(), _, _>(paint_pixels).unwrap();
		(name, painted(&world) == gated).xpect_eq((name, true));
	}
}

/// A still page handed to another painter is listed for it on the next frame,
/// and painted again as it is handed back.
#[beet_core::test]
fn a_still_page_changes_painter() {
	let mut world = world(vec![]);
	let root = busy_page(&mut world);
	for _ in 0..4 {
		world.run_schedule(PostParseTree);
	}
	let still = raster(&world, root);
	for is_rastered in [false, true] {
		world
			.get_mut::<PixelBuffer>(root)
			.unwrap()
			.set_rastered(is_rastered);
		world.run_schedule(PostParseTree);
		let buffer = world.get::<PixelBuffer>(root).unwrap();
		buffer.display_list().is_some().xpect_true();
		buffer.bytes().is_empty().xpect_eq(!is_rastered);
		(raster(&world, root) == still).xpect_true();
	}
}

/// A focused field's caret is a bar at the left edge of the letter it goes
/// before, or past the last.
#[cfg(feature = "keyboard")]
#[beet_core::test]
fn paints_a_caret_within() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(200, 80), rsx! {
		<input {(Value::str("milk"), Focus)}/>
	});
	let field = tagged(&mut world, "input");
	// the columns of text before a bar two pixels wide
	let column = |world: &World| {
		let list = world.get::<PixelBuffer>(root).unwrap();
		let paints = list
			.display_list()
			.unwrap()
			.paints()
			.map(|paint| &paint.primitive)
			.collect::<Vec<_>>();
		let bar = paints.iter().find_map(|paint| match paint {
			Primitive::Rect { rect, .. }
				if rect.size() == IVec2::new(2, 20) =>
			{
				Some(rect.min.x)
			}
			_ => None,
		});
		let text = paints.iter().find_map(|paint| match paint {
			Primitive::Glyphs { origin, .. } => Some(origin.x),
			_ => None,
		});
		(bar.unwrap() - text.unwrap()) / 10
	};
	column(&world).xpect_eq(4);
	world.entity_mut(field).insert(TextCaret::new("milk", 2));
	world.run_schedule(PostParseTree);
	column(&world).xpect_eq(2);
}

/// A point on a link's words resolves to the link's text, flowed inline by
/// its paragraph, with no painted cells to read.
#[beet_core::test]
fn hits_inline_text_by_its_rectangle() {
	let mut world = world(vec![]);
	paint(&mut world, UVec2::new(300, 80), rsx! {
		<p>"go to "<a href="/beet">"beet"</a></p>
	});
	let (lead, link) = (
		text_node(&mut world, "go to "),
		text_node(&mut world, "beet"),
	);
	let paragraph = world.get::<ChildOf>(lead).unwrap().parent();
	let surface = world.get::<ChildOf>(paragraph).unwrap().parent();
	let spans = world.get::<InlineRects>(paragraph).unwrap().0.clone();
	let center = |entity: Entity| {
		spans
			.iter()
			.find(|(span, _)| *span == entity)
			.map(|(_, rect)| rect.center())
			.unwrap()
	};
	let (on_lead, on_link) = (center(lead), center(link));
	world
		.with_state::<SurfaceHit, _>(|hit| {
			(
				hit.entity_at(surface, on_lead),
				hit.entity_at(surface, on_link),
			)
		})
		.xpect_eq((Some(lead), Some(link)));
	// past the text, the paragraph's own box
	world
		.with_state::<SurfaceHit, _>(|hit| {
			hit.entity_at(surface, IVec2::new(290, on_link.y))
		})
		.xpect_eq(Some(paragraph));
}

/// The shapes an `<svg>` draws agree with resvg's picture of its markup.
#[beet_core::test]
fn svg_agrees_with_resvg() {
	let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
		<rect x="10" y="10" width="40" height="30" rx="6" fill="#B3261E"/>
		<circle cx="70" cy="30" r="18" fill="#006C4F"/>
		<path d="M10 90 C30 50 70 50 90 90 Z" fill="#6750A4"/>
		<g transform="translate(50 70) rotate(45)">
			<rect x="-8" y="-8" width="16" height="16" fill="#FFB000"/>
		</g>
		<line x1="5" y1="95" x2="95" y2="55" stroke="#1D1B20" stroke-width="2"/>
	</svg>"##;
	let size = 512;
	let mut world = world(vec![]);
	// the same markup as a tree
	let root = world
		.spawn((
			PixelBuffer::new(UVec2::splat(size), PixelFormat::Rgb888),
			rsx! {
				<svg viewBox="0 0 100 100">
					<rect x="10" y="10" width="40" height="30" rx="6" fill="#B3261E"/>
					<circle cx="70" cy="30" r="18" fill="#006C4F"/>
					<path d="M10 90 C30 50 70 50 90 90 Z" fill="#6750A4"/>
					<g transform="translate(50 70) rotate(45)">
						<rect x="-8" y="-8" width="16" height="16" fill="#FFB000"/>
					</g>
					<line x1="5" y1="95" x2="95" y2="55" stroke="#1D1B20" stroke-width="2"/>
				</svg>
			},
		))
		.id();
	world.run_schedule(PostParseTree);
	let expected = SvgRasterizer::default()
		.parse(svg)
		.unwrap()
		.render(RasterFit::Width(size))
		.unwrap();
	raster(&world, root).xpect_agrees_with(&expected);
}

/// The png renderer lays a page out at the asked width and, with no height
/// asked, paints it as tall as it measured: the same picture a request for
/// that height draws.
#[beet_core::test]
fn renders_a_page_as_tall_as_its_content() {
	use beet_net::prelude::*;
	let mut world = world(vec![]);
	let root = world
		.spawn(Classes::new([classes::PAGE]))
		.with_child(rsx! {
			<h1>"Beet"</h1>
			<p>"A page on a display, its words wrapped at the asked width."</p>
		})
		.id();
	world.run_schedule(PostParseTree);
	let mut render = |params: &[(&str, &str)]| {
		let request = params
			.iter()
			.fold(
				Request::get("/")
					.with_header::<header::Accept>(vec![MediaType::PixelPng]),
				|request, (key, value)| request.with_param(key, value),
			)
			.parts()
			.clone();
		let png = PixelRenderer
			.render(&mut RenderContext::new(&mut world, root, &request))
			.unwrap();
		png.media_type().xpect_eq(MediaType::PixelPng);
		Raster::from_png(png.bytes()).unwrap()
	};
	let page = render(&[("pixel-width", "200")]);
	page.width().xpect_eq(200);
	// taller than one line, since the paragraph wraps
	(page.height() > 60).xpect_true();
	let height = page.height().to_string();
	render(&[("pixel-width", "200"), ("pixel-height", &height)]).xpect_eq(page);
}

/// A nested list's bullets paint in their gutters, and a scroll container
/// paints its track and thumb in the gutter it reserves.
#[beet_core::test]
fn paints_list_markers_and_a_scrollbar() {
	let mut world = world(vec![
		Rule::class("scroller")
			.with_value(Height, Length::Px(80.))
			.with_value(OverflowXProp, Overflow::Hidden)
			.with_value(OverflowYProp, Overflow::Scroll),
	]);
	let root = paint(&mut world, UVec2::new(240, 200), rsx! {
		<ul>
			<li>"one"</li>
			<li>
				"two"
				<ul><li>"inner"</li></ul>
			</li>
		</ul>
		<div class="scroller">
			<p>"a"</p><p>"b"</p><p>"c"</p><p>"d"</p><p>"e"</p><p>"f"</p>
		</div>
	});
	raster(&world, root).xpect_file_snapshot_as("list-and-scrollbar");
}

/// What a browser never lays out stays out of a page of pixels too: a hidden
/// element, a hidden input and a select's options, its label the one chosen.
#[beet_core::test]
fn leaves_out_what_a_browser_does() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(240, 120), rsx! {
		<p>"shown"</p>
		<p hidden>"absent"</p>
		<input type="hidden" value="secret"/>
		<select><option value="one">"One"</option><option>"Two"</option></select>
	});
	painted_texts(&world, root)
		.xpect_eq(vec!["shown".to_string(), "One ▾".to_string()]);
}

/// A picture is a css px to each of its own, whatever a css px is worth.
#[beet_core::test]
fn a_picture_grows_with_the_scale() {
	let width_at = |scale: f32| {
		let mut world = world(vec![]);
		let root = world
			.spawn((
				PixelBuffer::new(UVec2::splat(200), PixelFormat::Rgb888),
				PixelBuffer::metrics(scale),
				SurfaceRef::self_referential(),
			))
			.with_child((
				Element::new("img"),
				PixelFrame::filled(UVec2::new(40, 20), [255; 4]),
			))
			.id();
		world.run_schedule(PostParseTree);
		world
			.get::<PixelBuffer>(root)
			.unwrap()
			.display_list()
			.unwrap()
			.paints()
			.find_map(|paint| match &paint.primitive {
				Primitive::Image { rect, .. } => Some(rect.size()),
				_ => None,
			})
			.unwrap()
	};
	width_at(1.).xpect_eq(IVec2::new(40, 20));
	width_at(2.).xpect_eq(IVec2::new(80, 40));
}

/// A closed group's caret points right and an open one's down, the glyphs a
/// terminal shows, where a browser rotates one.
#[beet_core::test]
fn a_group_says_whether_it_is_open() {
	let mut world = world(vec![]);
	let group = || Classes::new([classes::SIDEBAR_GROUP]);
	let root = paint(&mut world, UVec2::new(240, 120), rsx! {
		<details {group()}>
			<summary>{crate::widgets::sidebar_caret_glyphs()}</summary>
		</details>
		<details {group()} open>
			<summary>{crate::widgets::sidebar_caret_glyphs()}</summary>
		</details>
	});
	painted_texts(&world, root)
		.xpect_eq(vec!["▸".to_string(), "▾".to_string()]);
}

/// A checkbox is its whole box, in a line of text and as a row's own item.
#[beet_core::test]
fn paints_checkboxes() {
	let mut world = world(vec![
		Rule::class("row").with_value(DisplayProp, Display::Flex),
	]);
	let root = paint(&mut world, UVec2::new(160, 60), rsx! {
		<p><input type="checkbox" class="checkbox"/>" idle"</p>
		<div class="row">
			<input type="checkbox" class="checkbox" checked/>
			<span>"done"</span>
		</div>
	});
	raster(&world, root).xpect_file_snapshot_as("checkboxes");
}

/// An svg's text sets in the bitmap face at its scaled size, centered on
/// its anchor, over the shapes before it.
#[beet_core::test]
fn paints_svg_text() {
	let mut world = world(vec![]);
	let root = paint(&mut world, UVec2::new(200, 100), rsx! {
		<svg viewBox="0 0 100 50">
			<rect x="5" y="5" width="90" height="40" rx="8" fill="#FFD8E4"/>
			<text x="50" y="32" font-size="20" text-anchor="middle" fill="#B3261E">
				"Beet"
			</text>
		</svg>
	});
	raster(&world, root).xpect_file_snapshot_as("svg-text");
}

/// A page longer than a screen no control scrolls opens on what its controls
/// press, the words above them scrolled away, and only where the surface
/// reveals its claims.
#[cfg(feature = "serde")]
#[beet_core::test]
fn reveals_what_its_controls_press() {
	let offset = |reveal: bool| {
		let mut world =
			(PixelPlugin, MaterialStylePlugin::default(), IntentPlugin)
				.into_world();
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::new()
					.with_selector(Selector::class(classes::PAGE))
					.with_value(OverflowYProp, Overflow::Auto),
				Rule::class("press")
					.with_value(Activate, ControlBinding::new("ButtonA")),
			]);
		let size = UVec2::new(135, 240);
		let root = world
			.spawn((
				Element::new("body"),
				PixelBuffer::new(size, PixelFormat::Rgb888),
				Classes::new([classes::PAGE]),
			))
			.id();
		world.entity_mut(root).insert(SurfaceRef(root));
		if reveal {
			world.entity_mut(root).insert(RevealClaims);
		}
		world.entity_mut(root).with_child(rsx! {
			<main>
				<h1>"Counter"</h1>
				<p>"A reactive counter with no rust: each button runs a two-line event script that mutates a document field, and the count reads it back."</p>
				<section>"You have clicked 0 times."</section>
				<div>
					<button class="btn-filled press">"More"</button>
					<button class="btn-tonal press">"Less"</button>
				</div>
			</main>
		});
		for _ in 0..3 {
			world.run_schedule(PreUpdate);
			world.run_schedule(PostParseTree);
		}
		let offset = world.get::<ScrollPosition>(root).unwrap().offset.y;
		let visible = world
			.query::<(&Element, &LayoutRect)>()
			.iter(&world)
			.filter(|(element, _)| {
				matches!(element.tag(), "section" | "button")
			})
			.map(|(_, rect)| {
				rect.0.min.y >= offset && rect.0.max.y <= offset + size.y as i32
			})
			.collect::<Vec<_>>();
		(offset, visible)
	};
	let (still, _) = offset(false);
	still.xpect_eq(0);
	let (scrolled, visible) = offset(true);
	(scrolled > 0).xpect_true();
	visible.xpect_eq(vec![true, true, true]);
}

/// REGRESSION: what is focused below the fold stopped a pixel from the edge,
/// its context a terminal's one cell. It keeps a line of text.
#[beet_core::test]
fn a_focused_line_keeps_a_line_of_context() {
	let mut world = world(vec![
		Rule::new()
			.with_selector(Selector::class(classes::PAGE))
			.with_value(OverflowYProp, Overflow::Auto),
	]);
	let size = UVec2::new(200, 100);
	let root = paint(&mut world, size, rsx! {
		<main>
			{(0..20)
				.map(|i| rsx! { <p>{format!("line {i}")}</p> })
				.collect::<Vec<_>>()}
		</main>
	});
	let line = world
		.query::<(Entity, &Element)>()
		.iter(&world)
		.filter(|(_, element)| element.tag() == "p")
		.map(|(entity, _)| entity)
		.nth(12)
		.unwrap();
	// a page of its own surface, which its rule scrolls
	world
		.entity_mut(root)
		.insert((Element::new("body"), SurfaceRef(root)));
	world.entity_mut(line).insert(Focus);
	for _ in 0..2 {
		world.run_schedule(PreUpdate);
		world.run_schedule(PostParseTree);
	}
	let offset = world.get::<ScrollPosition>(root).unwrap().offset.y;
	let below =
		offset + size.y as i32 - world.get::<LayoutRect>(line).unwrap().0.max.y;
	let text = world.get::<TextMeasure>(root).unwrap().cell(1).y as i32;
	(text > 1).xpect_true();
	below.xpect_eq(text);
}

/// A terminal's glyphs: a frame of box drawing that joins, wide characters
/// over two columns each, marks over the letters they follow, braille, and a
/// box for a character the face lacks, each ending its line at the frame.
#[cfg(feature = "pixel_unicode")]
#[beet_core::test]
fn paints_a_terminals_glyphs() {
	let mut world = world(vec![
		Rule::tag("pre").with_value(Padding, Spacing::all(Length::Px(0.))),
	]);
	let root = paint(&mut world, UVec2::new(200, 160), rsx! {
		<pre>{"\
┌──────┬─────┐
│ café │ ±°µ │
│ e\u{301}n\u{303}o  │ ⣿⠿⠛ │
├──────┼─────┤
│ 中文 │ 한글│
│ ▁▃▅█ │ 🦀  │
└──────┴─────┘"}</pre>
	});
	raster(&world, root).xpect_file_snapshot_as("terminal-glyphs");
}

/// A page styled before it is on a surface takes that surface's medium as it is
/// bound: its heading the ink of a page of pixels, not a terminal's accent.
#[beet_core::test]
fn a_page_bound_late_is_styled_for_its_surface() {
	let [early, late] = [false, true].map(|is_late| {
		let mut world = world(vec![]);
		let page = world
			.spawn((
				Classes::new([classes::PAGE]),
				rsx! { <main><h1>"Bound"</h1></main> },
			))
			.id();
		let surface = world
			.spawn(PixelBuffer::new(UVec2::new(240, 60), PixelFormat::Rgb888))
			.id();
		if is_late {
			world.run_schedule(PostParseTree);
		}
		world.spawn((Portal::new(page), ChildOf(surface)));
		world.run_schedule(PostParseTree);
		painted_texts(&world, surface).xpect_eq(vec!["Bound".to_string()]);
		raster(&world, surface)
	});
	(early == late).xpect_true();
}

/// A tree styled before its root is a surface takes that surface's medium as
/// it becomes one.
#[beet_core::test]
fn a_root_made_a_surface_late_is_styled_for_it() {
	let [early, late] = [false, true].map(|is_late| {
		let mut world = world(vec![]);
		let root = world
			.spawn(Classes::new([classes::PAGE]))
			.with_child(rsx! { <main><h1>"Bound"</h1></main> })
			.id();
		if is_late {
			world.run_schedule(PostParseTree);
		}
		world
			.entity_mut(root)
			.insert(PixelBuffer::new(UVec2::new(240, 60), PixelFormat::Rgb888));
		world.run_schedule(PostParseTree);
		painted_texts(&world, root).xpect_eq(vec!["Bound".to_string()]);
		raster(&world, root)
	});
	(early == late).xpect_true();
}

/// A grid is one sheet: a wide glyph drawn in its own color over both its
/// cells, though only the second is selected, a line drawn across a blank, a
/// character with a mark over it one symbol, and one of no color the view's.
#[beet_core::test]
fn paints_a_grid_as_one_sheet() {
	let ink = Color::srgb(1., 0., 0.);
	let paper = Color::srgb(0., 0., 1.);
	let mut world = world(vec![]);
	let root =
		paint(&mut world, UVec2::new(80, 60), rsx! { <main><p/></main> });
	let view = tagged(&mut world, "p");
	let mut grid = CellGrid::new(UVec2::new(5, 1))
		.with_selection(Some((UVec2::X, UVec2::X)));
	for (column, symbol) in [(0, "中"), (2, " "), (3, "e\u{301}")] {
		let style = VisualStyle {
			foreground: Some(ink),
			background: Some(paper),
			decoration_line: DecorationLine {
				underline: true,
				..default()
			},
			..default()
		};
		let cell = Cell::new(symbol, style, view);
		grid.buffer_mut().set(UVec2::new(column, 0), cell);
	}
	let plain = Cell::new("p", VisualStyle::default(), view);
	grid.buffer_mut().set(UVec2::new(4, 0), plain);
	let subject = world.spawn(grid).id();
	let view_ink = Color::srgb(0., 1., 0.);
	world
		.entity_mut(view)
		.insert((<SubjectRef as Relationship>::from(subject), inline_class![
			(ForegroundColor, view_ink)
		]));
	world.run_schedule(PostParseTree);
	painted_texts(&world, root).xpect_empty();
	let sheet = world
		.get::<PixelBuffer>(root)
		.unwrap()
		.display_list()
		.unwrap()
		.paints()
		.find_map(|paint| match &paint.primitive {
			Primitive::Cells(sheet) => Some(sheet),
			_ => None,
		})
		.unwrap();
	let cells = sheet.rows().next().unwrap();
	cells
		.iter()
		.map(|cell| (cell.symbol.as_deref(), cell.column, cell.lines.underline))
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			(Some("中"), 0, true),
			(Some("中"), 1, true),
			(None, 0, true),
			(Some("e\u{301}"), 0, true),
			(Some("p"), 0, false),
		]);
	cells[..4]
		.iter()
		.all(|cell| cell.ink == ink.into())
		.xpect_true();
	cells[4].ink.xpect_eq(view_ink.into());
	// the selected half alone has the others' background swapped away
	cells[0].background.xpect_eq(paper.into());
	cells[1].background.xpect_not_eq(paper.into());
}

/// A page longer than its screen scrolls down and never across, a line as wide
/// as the screen wrapped beside the bar it did not know of.
#[beet_core::test]
fn a_long_page_never_scrolls_across() {
	let mut world = world(vec![
		Rule::new()
			.with_selector(Selector::class(classes::PAGE))
			.with_value(OverflowYProp, Overflow::Auto),
		Rule::class("capped").with_value(MaxWidth, Length::Rem(20.)),
	]);
	// a small landscape screen and a smaller portrait one
	for size in [UVec2::new(320, 120), UVec2::new(135, 240)] {
		let root = world
			.spawn((
				PixelBuffer::new(size, PixelFormat::Rgb888),
				// what the page's rules reach
				Element::new("body"),
				Classes::new([classes::PAGE]),
			))
			.with_child(rsx! {
				<article>
					// its first line is the landscape screen's 32 characters
					<p>"thirty two characters fill a row and the rest is wrapped under"</p>
					<div class="capped">
						<p>"You have clicked 0 times."</p>
						<div><button>"More"</button><button>"Less"</button></div>
					</div>
				</article>
			})
			.id();
		world.run_schedule(PostParseTree);
		let max = world.get::<ScrollPosition>(root).unwrap().max;
		(max.y > 0).xpect_true();
		max.x.xpect_eq(0);
	}
}
