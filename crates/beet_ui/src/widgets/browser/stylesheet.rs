//! `Stylesheet` widget — emits the rule set its scope resolves as an inline
//! `<style>`.
//!
//! Web target only: it reads the [`RuleSet`] layers of its scope at scene
//! build via [`StyleQuery`] and bakes the built CSS into a `<style>` element,
//! so callers drop it into the document `<head>` instead of hand-assembling a
//! `<style>{css}</style>` string. A rule registered after the bake (an async
//! widget's inline rule, a `<Mermaid src>` pinning its picture's width once
//! the file lands) reaches the sheet through [`refresh_stylesheets`], and a
//! sheet spawned while no rule set changed reuses the last bake of its scope
//! ([`StylesheetBakes`]), so a page per request does not rebuild the sheet.
//!
//! The sheet also bakes each distinct [`InlineTokens`] of its page
//! ([`StyleQuery::inline_rules`]), again before a one-shot render
//! ([`settle_stylesheets`]) where one changed since. A live page leaves them
//! be, its DOM setting each element's own properties as they change.
//!
//! In a tab the served head is the page's own, which the DOM sink never
//! paints, so a sheet re-baked there (a theme its user's layer recolors) is
//! carried into the served sheet it baked ([`BakedStylesheet::ATTRIBUTE`]) by
//! `paint_stylesheets`.
use crate::prelude::*;
use crate::style::CssBuilder;
use crate::style::CssTokenMap;
use crate::style::StyleQuery;
use beet_core::prelude::*;

/// Registers the [`Stylesheet`] tag and keeps every sheet a page carries
/// current, a rule registered after a sheet baked reaching it. Every build
/// holds it, no family of widgets a page might do without.
#[derive(Default)]
pub struct StylesheetPlugin;

impl Plugin for StylesheetPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<Stylesheet>();
		// gated on a sheet existing, as a sheet only bakes where the style
		// resources are (a world without them, ie a bare markdown parse, has
		// no `StyleQuery`). The bake cache lives beside the system that
		// invalidates it.
		app.init_resource::<StylesheetBakes>().add_systems(
			beet_core::prelude::PostParseTree,
			refresh_stylesheets
				.run_if(any_with_component::<BakedStylesheet>)
				.after(crate::style::ResolveStylesSet),
		);
		// a tab never runs `PostParseTree`: its sheets re-bake beside the DOM
		// pass, which carries them into the served head
		#[cfg(target_arch = "wasm32")]
		app.add_systems(
			PostUpdate,
			(refresh_stylesheets, paint_stylesheets)
				.chain()
				.run_if(any_with_component::<BakedStylesheet>)
				.before(crate::prelude::DomRenderSet),
		);
	}
}

/// Emits the CSS built from the rule set its scope resolves as an inline
/// `<style>` element, so a page under a themed subtree carries that subtree's
/// tones.
///
/// `minify` toggles whitespace stripping (off by default, for readable dev
/// output). Variable names use [`FormatVariables::short`].
#[template(system)]
pub fn Stylesheet(
	#[prop] minify: bool,
	entity: Entity,
	style: StyleQuery,
	mut bakes: Option<ResMut<StylesheetBakes>>,
) -> impl Bundle {
	let css =
		StylesheetBakes::bake(bakes.as_deref_mut(), &style, entity, minify);
	rsx! {
		<style {BakedStylesheet { minify }} data-beet-sheet>{css}</style>
	}
}

/// A `<style>` [`Stylesheet`] baked from the rule set, its one text child the
/// css, re-baked by [`refresh_stylesheets`] when the rule set changes after.
#[derive(Component)]
pub struct BakedStylesheet {
	minify: bool,
}

impl BakedStylesheet {
	/// The attribute a baked sheet is served with, by which a tab finds the
	/// served sheets its page's re-bakes land in, in document order.
	pub const ATTRIBUTE: &'static str = "data-beet-sheet";
}

/// The css each scope's sheet last baked, keyed by its layers
/// ([`StyleQuery::layers`]), its page's [`InlineTokens`] and `minify`, so a
/// sheet spawned under rule sets unchanged since reuses it rather than
/// re-baking the whole sheet.
///
/// Present only where [`refresh_stylesheets`] is scheduled, which empties it
/// on the same `Changed<RuleSet>` (or [`CssTokenMap`] change) that re-bakes
/// every live sheet, so a sheet built in the window before it runs is
/// re-baked with the rest and a cached bake cannot go stale.
#[derive(Default, Resource)]
pub(crate) struct StylesheetBakes {
	css: HashMap<(Vec<Entity>, Vec<SmolStr>, bool), String>,
	/// Bakes run, so a test can count them.
	#[cfg(test)]
	count: usize,
}

impl StylesheetBakes {
	/// The css `entity` resolves, from `bakes` where it holds the scope's,
	/// empty on a build failure (logged, never cached).
	fn bake(
		bakes: Option<&mut Self>,
		style: &StyleQuery,
		entity: Entity,
		minify: bool,
	) -> String {
		let Some(bakes) = bakes else {
			return Self::build(style, entity, minify).unwrap_or_default();
		};
		let inline = style
			.inline_rules(entity)
			.iter()
			.filter_map(|rule| match rule.selector() {
				Selector::Class(class) => Some(class.clone()),
				_ => None,
			})
			.collect();
		let key = (style.layers(entity), inline, minify);
		if let Some(css) = bakes.css.get(&key) {
			return css.clone();
		}
		#[cfg(test)]
		{
			bakes.count += 1;
		}
		let Some(css) = Self::build(style, entity, minify) else {
			return String::new();
		};
		bakes.css.insert(key, css.clone());
		css
	}

	/// The rule set `entity` resolves as css, `None` on a build failure
	/// (logged).
	fn build(
		style: &StyleQuery,
		entity: Entity,
		minify: bool,
	) -> Option<String> {
		style
			.build_css(entity, &CssBuilder::page(minify))
			.map_err(|err| error!("Stylesheet: failed to build css: {err}"))
			.ok()
	}
}

/// Re-bake every [`BakedStylesheet`] when a rule set changed since this last
/// ran, so a rule registered after a sheet was built is in it. Runs in
/// `PostParseTree`, and through [`settle_stylesheets`] before a one-shot
/// render, which builds a page between frames.
pub(crate) fn refresh_stylesheets(
	changed: Query<(), Changed<RuleSet>>,
	css_map: Res<CssTokenMap>,
	bakes: Option<ResMut<StylesheetBakes>>,
	params: ParamSet<(StyleQuery, Query<&mut Value>)>,
	sheets: Query<(Entity, &BakedStylesheet, &Children)>,
) {
	if changed.is_empty() && !css_map.is_changed() {
		return;
	}
	rebake(bakes, params, sheets);
}

/// [`refresh_stylesheets`], also re-baking where an [`InlineTokens`] changed
/// or went since this last ran: the one-shot render's, whose page is built
/// between frames.
fn refresh_page_stylesheets(
	changed: Query<(), Changed<RuleSet>>,
	restyled: Query<(), Changed<InlineTokens>>,
	mut unstyled: RemovedComponents<InlineTokens>,
	css_map: Res<CssTokenMap>,
	bakes: Option<ResMut<StylesheetBakes>>,
	params: ParamSet<(StyleQuery, Query<&mut Value>)>,
	sheets: Query<(Entity, &BakedStylesheet, &Children)>,
) {
	if changed.is_empty()
		&& restyled.is_empty()
		&& unstyled.read().next().is_none()
		&& !css_map.is_changed()
	{
		return;
	}
	rebake(bakes, params, sheets);
}

/// Bake every [`BakedStylesheet`] again, emptying the cache first.
fn rebake(
	mut bakes: Option<ResMut<StylesheetBakes>>,
	// the style query reads every `Value`, the bake lands after it
	mut params: ParamSet<(StyleQuery, Query<&mut Value>)>,
	sheets: Query<(Entity, &BakedStylesheet, &Children)>,
) {
	// every cached bake predates the change, and sheets of one scope share
	// the fresh one
	if let Some(bakes) = bakes.as_mut() {
		bakes.css.clear();
	}
	let baked: Vec<(Entity, String)> = sheets
		.iter()
		.filter_map(|(entity, sheet, children)| {
			let text = *children.first()?;
			let css = StylesheetBakes::bake(
				bakes.as_deref_mut(),
				&params.p0(),
				entity,
				sheet.minify,
			);
			Some((text, css))
		})
		.collect();
	for (text, css) in baked {
		if let Ok(mut value) = params.p1().get_mut(text) {
			value.set_if_neq(Value::str(css));
		}
	}
}

/// System: carry the css each painted page's sheets bake into the served
/// head, the page's sheets in tree order matched to the served
/// [`BakedStylesheet::ATTRIBUTE`] sheets in document order. Runs where a sheet
/// re-baked, a page landed or a page was first painted, so a theme recolored
/// in the tab recolors the page it shows. A world painting no page into a
/// document, a service worker's, has no head to carry them into and leaves
/// them be.
#[cfg(target_arch = "wasm32")]
pub(crate) fn paint_stylesheets(
	changed: Query<&ChildOf, Changed<Value>>,
	landed: Query<(), Or<(Changed<SurfaceRefs>, Added<DomNode>)>>,
	surfaces: Query<&SurfaceRefs, With<DomNode>>,
	tree: RenderTreeQuery,
	sheets: Query<&Children, With<BakedStylesheet>>,
	texts: Query<&Value>,
) {
	let rebaked = changed
		.iter()
		.any(|parent| sheets.contains(parent.parent()));
	if surfaces.is_empty() || (!rebaked && landed.is_empty()) {
		return;
	}
	let Some(Ok(served)) = web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| document.head())
		.map(|head| {
			head.query_selector_all(&format!(
				"style[{}]",
				BakedStylesheet::ATTRIBUTE
			))
		})
	else {
		return;
	};
	let baked = surfaces.iter().flat_map(|surface| {
		tree.iter_descendants_inclusive_depth_first(surface.page())
			.filter_map(|entity| sheets.get(entity).ok())
			.filter_map(|children| texts.get(*children.first()?).ok())
			.collect::<Vec<_>>()
	});
	for (index, css) in baked.enumerate() {
		let Some(sheet) = served.item(index as u32) else {
			break;
		};
		let css = css.to_string();
		if sheet.text_content().as_deref() != Some(css.as_str()) {
			sheet.set_text_content(Some(&css));
		}
	}
}

/// Bring every [`BakedStylesheet`] up to its rule set before a one-shot
/// render. A no-op in a world without one.
pub(crate) fn settle_stylesheets(world: &mut World) {
	if world
		.query_filtered::<(), With<BakedStylesheet>>()
		.iter(world)
		.next()
		.is_none()
	{
		return;
	}
	if let Err(err) = world.run_system_cached(refresh_page_stylesheets) {
		world.handle_command_error::<BakedStylesheet>(err.into());
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::style::Length;
	use crate::style::material::MaterialStylePlugin;
	use crate::style::properties::MaxWidth;

	fn style_world() -> World {
		(TemplatePlugin, MaterialStylePlugin, StylePlugin).into_world()
	}

	fn spawn_sheet(world: &mut World) -> Entity {
		world.spawn_template(rsx! { <Stylesheet/> }).unwrap().id()
	}

	fn html(world: &mut World, sheet: Entity) -> String {
		crate::widgets::test_ext::render_world(world, sheet)
	}

	/// A late rule, the way a widget's inline class registers one.
	fn spawn_late_rule(world: &mut World) {
		world.spawn((Element::new("div"), inline_class![(
			MaxWidth,
			Length::Px(42.)
		)]));
	}

	/// A sheet re-baking in a world painting no page, a service worker's
	/// with no `window`, is left be rather than carried into a head.
	///
	/// REGRESSION: beet.org's service worker panicked reaching for the head
	/// as a page it rendered re-baked its sheet, and hung every navigation
	/// after.
	#[cfg(target_arch = "wasm32")]
	#[beet_core::test]
	fn a_sheet_rebaked_with_no_page_paints_nothing() {
		let mut world = style_world();
		let sheet = spawn_sheet(&mut world);
		world.run_system_cached(paint_stylesheets).unwrap();
		spawn_late_rule(&mut world);
		settle_stylesheets(&mut world);
		world.run_system_cached(paint_stylesheets).unwrap();
		html(&mut world, sheet).xpect_contains("42px");
	}

	/// A rule registered after the sheet baked (an async widget's) is in the
	/// sheet once it settles, and a settle with nothing new leaves it be.
	#[beet_core::test]
	fn follows_late_rules() {
		let mut world = style_world();
		let head = spawn_sheet(&mut world);
		let html = |world: &mut World| html(world, head);
		let baked = html(&mut world);
		baked
			.xref()
			.xpect_contains("<style data-beet-sheet>")
			.xnot()
			.xpect_contains("max-width: 42px");
		spawn_late_rule(&mut world);
		settle_stylesheets(&mut world);
		html(&mut world).xpect_contains("max-width: 42px");
		// steady: another settle changes nothing
		let settled = html(&mut world);
		settle_stylesheets(&mut world);
		html(&mut world).xpect_eq(settled);
	}

	/// A sheet spawned under an unchanged rule set reuses the last bake of its
	/// scope, and a rule change re-bakes once for every sheet of the scope.
	#[beet_core::test]
	fn bakes_once_per_rule_set_change() {
		let mut world = style_world();
		world.init_resource::<StylesheetBakes>();
		let bakes = |world: &World| world.resource::<StylesheetBakes>().count;
		let first = spawn_sheet(&mut world);
		settle_stylesheets(&mut world);
		let baked = bakes(&world);
		// unchanged: the second sheet bakes nothing and matches the first
		let second = spawn_sheet(&mut world);
		settle_stylesheets(&mut world);
		bakes(&world).xpect_eq(baked);
		html(&mut world, second).xpect_eq(html(&mut world, first));
		// a rule change: both live sheets re-bake through one bake
		spawn_late_rule(&mut world);
		settle_stylesheets(&mut world);
		bakes(&world).xpect_eq(baked + 1);
		html(&mut world, first).xpect_contains("max-width: 42px");
		html(&mut world, second).xpect_contains("max-width: 42px");
		// and a sheet after it reuses that bake, the late rule in it
		let third = spawn_sheet(&mut world);
		bakes(&world).xpect_eq(baked + 1);
		html(&mut world, third).xpect_contains("max-width: 42px");
	}

	/// The widgets' own sheet system follows a late rule, and is marked with no
	/// cargo feature, so a build holding no family of widgets has it too.
	///
	/// REGRESSION: it came with the `chrome` widgets, so a package naming none
	/// of them ran in a tab whose sheet stayed as it was served, and every
	/// toast shown there was bare text beneath the page.
	#[beet_core::test]
	fn every_build_keeps_its_sheets_current() {
		let mut world = world_ext::ui_world();
		let registry = world.resource::<AppTypeRegistry>().clone();
		ReflectCargoFeature::feature_of(
			&registry.read(),
			core::any::TypeId::of::<Stylesheet>(),
		)
		.xpect_none();
		let mut world = (
			TemplatePlugin,
			MaterialStylePlugin,
			StylePlugin,
			StylesheetPlugin,
		)
			.into_world();
		let sheet = spawn_sheet(&mut world);
		spawn_late_rule(&mut world);
		world.run_schedule(beet_core::prelude::PostParseTree);
		let text = world.get::<Children>(sheet).unwrap()[0];
		world
			.get::<Value>(text)
			.unwrap()
			.to_string()
			.xpect_contains("max-width: 42px");
	}
}
