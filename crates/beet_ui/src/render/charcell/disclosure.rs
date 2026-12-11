//! The generic ARIA disclosure pattern for the charcell runtime: a control
//! carrying `aria-controls` toggles `aria-hidden` on the element it references,
//! and styling reacts through attribute selectors (eg
//! `.sidebar:not([aria-hidden="false"])`), so one rule drives both the browser
//! and this runtime. The web twin is the menu-button wiring in
//! `widgets/chrome/sidebar.js`; the breakpoint seeding that pairs with it
//! lives in `widgets::sync_sidebar_breakpoint`.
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
		let mut world = (TemplatePlugin, DocumentPlugin).into_world();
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
