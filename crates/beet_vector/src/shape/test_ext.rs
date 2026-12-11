//! Harness for the shape tests: a world drawing shapes in the material
//! tones, and what each target reads, an element as markup, a page and its
//! sheet as the web serves them, and an svg as the terminal rasterizes it.
use crate::prelude::*;
use beet_net::prelude::*;
use beet_ui::style::CssBuilder;
use beet_ui::style::StyleQuery;
use beet_ui::style::material::MaterialStylePlugin;

/// A world drawing shapes in the material tones, errors recorded rather
/// than raised.
pub(super) fn world() -> World {
	let mut world =
		(MinimalPlugins, MaterialStylePlugin::default(), VectorPlugin)
			.into_world();
	RaisedErrors::record(&mut world);
	world
}

/// `entity`'s tag, attributes and text as markup would write them.
pub(super) fn element(world: &mut World, entity: Entity) -> String {
	world.with_state::<ElementQuery, _>(|elements| {
		let view = elements.get(entity).unwrap();
		let attributes = view
			.attributes
			.iter()
			.map(|attr| format!(" {}=\"{}\"", attr.key(), attr.value))
			.collect::<String>();
		let text = view
			.inner_text
			.map(|(_, text)| text.to_string())
			.unwrap_or_default();
		format!("<{}{attributes}>{text}", view.tag())
	})
}

/// The attribute `key` of `entity`'s element, if written.
pub(super) fn attribute(
	world: &mut World,
	entity: Entity,
	key: &str,
) -> Option<String> {
	ElementWorldMut::new(world.entity_mut(entity))
		.attribute(key)
		.map(|value| value.to_string())
}

/// `root`'s tree as the web serves it, and the sheet its page bakes.
pub(super) fn web(world: &mut World, root: Entity) -> (String, String) {
	let html = HtmlRenderer::new()
		.render(&mut RenderContext::new(
			world,
			root,
			&RequestParts::default(),
		))
		.unwrap()
		.to_string();
	let css = world
		.with_state::<StyleQuery, _>(|style| {
			style.build_css(root, &CssBuilder::page(false))
		})
		.unwrap();
	(html, css)
}

/// The `<svg>` `view` as the terminal rasterizes it, once the tree has
/// settled.
pub(super) fn raster(world: &mut World, view: Entity) -> String {
	world.run_schedule(PostParseTree);
	world
		.with_state::<SvgRasterMarkup, _>(|markup| markup.write(view))
		.unwrap()
}
