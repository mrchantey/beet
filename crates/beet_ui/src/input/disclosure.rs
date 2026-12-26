//! What a click opens and shuts on a surface Beet paints, which a browser does
//! itself or a script does for it: a `<summary>` its `<details>`, and a control
//! carrying `aria-controls` the element it names.
//!
//! The second is the generic ARIA disclosure pattern, `aria-hidden` toggled on
//! the element referenced and styling reacting through attribute selectors (eg
//! `.sidebar:not([aria-hidden="false"])`), so one rule drives both the browser
//! and this runtime. Its web twin is the menu-button wiring in
//! `widgets/chrome/sidebar.js`, and the breakpoint seeding that pairs with it
//! `widgets::sync_sidebar_breakpoint`.
use crate::prelude::*;
use beet_core::prelude::*;

/// Observer: clicking an element that carries `aria-controls` toggles
/// `aria-hidden` on the element it references by id — the ARIA disclosure
/// pattern, eg the header `MenuButton` collapsing the sidebar rail. The native
/// twin of the menu-button click in `widgets/chrome/sidebar.js`, with its exact
/// semantics: the target is hidden when the attribute is `"true"` (absent
/// counts as shown), and a click flips between the two.
///
/// Generic: any BSX control referencing a target id toggles it, no per-widget
/// system required. The id resolves within the clicked tree (up to its render
/// root, then down across [`Portal`] boundaries), so one surface's toggle never
/// reaches another session's tree. Keyboard activation rides along for free:
/// a focused button's Enter/Space synthesizes the same [`PointerUp`].
pub(crate) fn toggle_aria_controls_on_click(
	ev: On<PointerUp>,
	surfaces: SurfaceQuery,
	tree: RenderTreeQuery,
	mut elements: ElementQueryMut,
) {
	let control = ev.event_target();
	let Some(id) = elements
		.get(control)
		.ok()
		.and_then(|control| control.attribute_str("aria-controls"))
		.map(SmolStr::new)
	else {
		return;
	};
	let root = surfaces.render_root(control);
	let Some(mut target) = tree
		.find_by_id(root, &id, &elements)
		.and_then(|target| elements.get_mut(target).ok())
	else {
		return;
	};
	// hidden only when explicitly "true", exactly like the script's `isHidden`
	let hidden = target.attribute_str("aria-hidden") == Some("true");
	target.set_attribute("aria-hidden", if hidden { "false" } else { "true" });
}

/// Observer: clicking a `<summary>` toggles its `<details>` open/closed, the
/// stand-in for a browser's native disclosure.
///
/// A click that travelled through an `<a>` inside the summary is a link
/// activation (a sidebar branch route) and navigates instead, so only the caret
/// or a plain-summary click toggles. The cascade re-resolves the subtree,
/// restoring the collapsed body's display when it reopens.
pub(crate) fn toggle_details_on_click(
	ev: On<PointerUp>,
	elements: Query<(Entity, &Element)>,
	parents: Query<&ChildOf>,
	mut attributes: ElementQueryMut,
) {
	let summary = ev.event_target();
	if !elements
		.get(summary)
		.is_ok_and(|(_, element)| element.tag() == "summary")
	{
		return;
	}
	// a click through an inner `<a>` navigates; the caret/plain summary toggles.
	if click_through_link(
		ev.original_event_target(),
		summary,
		&elements,
		&parents,
	) {
		return;
	}
	let Some(details) = nearest_details(summary, &elements, &parents) else {
		return;
	};
	if let Ok(mut details) = attributes.get_mut(details) {
		details.toggle_attribute("open");
	}
}

/// Whether the path from `start` up to `summary` passes through an `<a>`, ie the
/// click landed on a link nested in the summary.
fn click_through_link(
	start: Entity,
	summary: Entity,
	elements: &Query<(Entity, &Element)>,
	parents: &Query<&ChildOf>,
) -> bool {
	let mut current = start;
	loop {
		if current == summary {
			return false;
		}
		if elements.get(current).is_ok_and(|(_, el)| el.tag() == "a") {
			return true;
		}
		match parents.get(current) {
			Ok(parent) => current = parent.parent(),
			Err(_) => return false,
		}
	}
}

/// The nearest `<details>` ancestor of `summary`.
fn nearest_details(
	summary: Entity,
	elements: &Query<(Entity, &Element)>,
	parents: &Query<&ChildOf>,
) -> Option<Entity> {
	let mut current = summary;
	while let Ok(parent) = parents.get(current) {
		let parent = parent.parent();
		if elements
			.get(parent)
			.is_ok_and(|(_, el)| el.tag() == "details")
		{
			return Some(parent);
		}
		current = parent;
	}
	None
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The string value of `key` on `entity`.
	fn attr(
		world: &mut World,
		entity: Entity,
		key: &'static str,
	) -> Option<SmolStr> {
		ElementWorldMut::new(world.entity_mut(entity))
			.attribute(key)
			.and_then(|value| value.as_str().ok())
			.map(SmolStr::new)
	}

	/// The entity of the sole element with `tag`.
	fn tag_entity(world: &mut World, tag: &str) -> Entity {
		let mut query = world.query::<(Entity, &Element)>();
		query
			.iter(world)
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// A world with the template substrate (which materializes rsx attributes
	/// as attribute entities) and the disclosure observer installed.
	fn world() -> World {
		let mut world = (TemplatePlugin, RecordPlugin).into_world();
		world.add_observer(toggle_aria_controls_on_click);
		world
	}

	// mirrors sidebar.js's menu-button wiring: the first click on an unseeded
	// target hides it (absent != "true"), the next shows it, and so on.
	#[beet_core::test]
	fn toggles_aria_hidden_on_target() {
		let mut world = world();
		world
			.spawn_template(rsx! {
				<div>
					<button aria-controls="sidebar">"三"</button>
					<nav id="sidebar">"nav"</nav>
				</div>
			})
			.unwrap();
		let (button, nav) = (
			tag_entity(&mut world, "button"),
			tag_entity(&mut world, "nav"),
		);
		world.entity_mut(button).trigger(PointerUp::new(button));
		world.flush();
		attr(&mut world, nav, "aria-hidden")
			.unwrap()
			.xpect_eq("true");
		world.entity_mut(button).trigger(PointerUp::new(button));
		world.flush();
		attr(&mut world, nav, "aria-hidden")
			.unwrap()
			.xpect_eq("false");
	}

	// the id resolves within the clicked tree only, so a control in one
	// surface's tree never toggles a same-id target in another's.
	#[beet_core::test]
	fn scoped_to_the_clicked_tree() {
		let mut world = world();
		world
			.spawn_template(rsx! {
				<div>
					<button aria-controls="sidebar">"三"</button>
				</div>
			})
			.unwrap();
		world
			.spawn_template(rsx! { <nav id="sidebar">"nav"</nav> })
			.unwrap();
		let (button, nav) = (
			tag_entity(&mut world, "button"),
			tag_entity(&mut world, "nav"),
		);
		world.entity_mut(button).trigger(PointerUp::new(button));
		attr(&mut world, nav, "aria-hidden").xpect_eq(None);
	}
}

#[cfg(all(test, feature = "tui"))]
mod details_test {
	use crate::prelude::*;
	use crate::render::charcell::test_host::TestHost;
	use crate::style::material::classes;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	/// The first element with `tag` in the host tree.
	fn element_by_tag(host: &mut TestHost, tag: &str) -> Entity {
		host.app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(host.app.world())
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	/// Trigger a `PointerUp` on `entity`, as the hit-test would on a click.
	fn click(host: &mut TestHost, entity: Entity) {
		let pointer = host.app.world_mut().spawn_empty().id();
		host.app
			.world_mut()
			.entity_mut(entity)
			.trigger(PointerUp::new(pointer));
		host.step();
		host.step();
	}

	/// Clicking a plain `<details>` summary toggles it open and closed: the body
	/// shows/hides and the caret flips, both reversibly.
	#[beet_core::test]
	fn click_summary_toggles_details() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		host.spawn_content(rsx! {
			<details><summary>"More"</summary><p>"Body text"</p></details>
		});
		host.step();
		// closed by default: caret points right, body hidden.
		host.frame_plain().as_str().xpect_contains("▸ More");
		host.frame_plain().xnot().xpect_contains("Body text");

		// click the summary: opens — caret down, body shown.
		let summary = element_by_tag(&mut host, "summary");
		click(&mut host, summary);
		host.frame_plain().as_str().xpect_contains("▾ More");
		host.frame_plain().xpect_contains("Body text");

		// click again: collapses back (the cascade restored the body, now hidden).
		click(&mut host, summary);
		host.frame_plain().as_str().xpect_contains("▸ More");
		host.frame_plain().xnot().xpect_contains("Body text");
	}

	/// A `<details>` is reachable and operable by keyboard: Tab focuses its
	/// summary and Enter toggles it.
	///
	/// The demo's edit mode is a disclosure, so a summary Tab skipped made the
	/// headline feature mouse-only.
	#[beet_core::test]
	fn tab_and_enter_toggle_details() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		host.spawn_content(rsx! {
			<details><summary>"More"</summary><p>"Body text"</p></details>
		});
		host.step();
		host.step();
		host.frame_plain().xnot().xpect_contains("Body text");

		// Tab reaches the summary ...
		host.send_input(b"\t");
		host.step();
		host.step();
		let summary = element_by_tag(&mut host, "summary");
		host.app
			.world()
			.entity(summary)
			.contains::<Focus>()
			.xpect_true();
		// ... and Enter opens it, through the same PointerUp the click path fires
		host.send_input(b"\r");
		host.step();
		host.step();
		host.frame_plain().xpect_contains("Body text");
	}

	/// A styled disclosure collapses every one of its several children, which is
	/// the shape a generated form takes: each row of a nested struct is its own
	/// `<label>`, and the material rule set gives a `<label>` a display of its
	/// own for the cascade to restore.
	#[beet_core::test]
	fn click_summary_collapses_every_styled_child() {
		let mut host = TestHost::sized(UVec2::new(40, 16));
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.spawn_content(rsx! {
			<form>
				<details open>
					<summary>"Row"</summary>
					<label>"first"<TextField/></label>
					<label>"second"<TextField/></label>
				</details>
			</form>
		});
		host.step();
		host.step();
		host.frame_plain()
			.as_str()
			.xpect_contains("first")
			.xpect_contains("second");

		let summary = element_by_tag(&mut host, "summary");
		click(&mut host, summary);
		host.frame_plain()
			.as_str()
			.xpect_contains("▸ Row")
			.xnot()
			.xpect_contains("first");
		host.frame_plain().xnot().xpect_contains("second");
	}

	/// Clicking a sidebar group's caret collapses and expands it, the cascade
	/// showing the caret's right glyph rather than a left marker, and nothing
	/// rewriting the scene: the web, rendering the same scene, rotates the
	/// down glyph instead, so a rewrite here once reached the web rotated
	/// (`▲`).
	#[beet_core::test]
	fn click_caret_toggles_sidebar_group() {
		let mut host = TestHost::sized(UVec2::new(40, 12));
		// the caret's glyphs are the material sidebar rules' to pick
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.spawn_content(rsx! {
			<details {Classes::new([classes::SIDEBAR_GROUP])} open>
				<summary {Classes::new([classes::SIDEBAR_SUMMARY])}>
					<span {Classes::new([classes::SIDEBAR_LABEL])}>"Group"</span>
					{crate::widgets::sidebar_caret_glyphs()}
				</summary>
				<ul {Classes::new([classes::SIDEBAR_LIST])}><li>"Child link"</li></ul>
			</details>
		});
		host.step();
		// open: caret down, child visible. No left marker.
		host.frame_plain()
			.as_str()
			.xpect_contains("▾")
			.xpect_contains("Child link")
			.xnot()
			.xpect_contains("▸");
		host.frame_plain().xnot().xpect_contains("▾ Group");

		// click the caret span: collapses — caret right, child gone.
		let caret = host
			.app
			.world_mut()
			.query::<(Entity, &Classes)>()
			.iter(host.app.world())
			.find(|(_, class_set)| {
				class_set.contains_name(&classes::SIDEBAR_CARET)
			})
			.map(|(entity, _)| entity)
			.unwrap();
		click(&mut host, caret);
		host.frame_plain()
			.as_str()
			.xpect_contains("▸")
			.xnot()
			.xpect_contains("▾");
		host.frame_plain().xnot().xpect_contains("Child link");
		// the scene's glyphs are as authored, both of them
		let mut glyphs = host
			.app
			.world_mut()
			.query::<&Value>()
			.iter(host.app.world())
			.filter_map(|value| value.as_str().ok().map(str::to_string))
			.filter(|text| text.contains(['▾', '▸']))
			.collect::<Vec<_>>();
		glyphs.sort();
		glyphs.xpect_eq(vec![" ▸".to_string(), " ▾".to_string()]);
	}
}
