//! [`ColorSchemeScript`]: an inline `<script>` applying the user's color
//! scheme before first paint.
//!
//! Web target only: non-web targets carry the scheme class directly on the
//! page body ([`UserScheme`]). Drop it into the document `<head>` (eg the
//! `head` slot) so the scheme is applied before the body paints, avoiding a
//! flash of the wrong one.
use crate::prelude::*;
use crate::style::material::classes;
use beet_core::prelude::*;

/// Emits the bundled color scheme script as an inline `<script>`.
///
/// The scheme is the [`scheme`](Theme::scheme) the user's theme sets, a
/// record their runtime keeps, of which a browser holds one synchronous copy,
/// the [`SchemePin`], applied over the OS `prefers-color-scheme` and under a
/// `?color-scheme=light|dark` pin by toggling the matching class on `<html>`.
/// Every tone the page wears is the stylesheet's, its runtime's or its
/// service worker's: the script reads nothing else. A change of the applied
/// scheme dispatches `beet-color-scheme` on `document`, and the script's
/// header comment lists what else it does. A pin also points the browser
/// chrome at that scheme's [`Head`](crate::prelude::Head) tint, so the
/// script belongs after `<Head>`'s metas, in its slot, where every layout
/// puts it.
#[template]
pub fn ColorSchemeScript() -> impl Bundle {
	// inject the shared names so the script, the style rules and the pin's
	// writer stay in lockstep.
	let body = format!(
		"const LIGHT_SCHEME={:?},DARK_SCHEME={:?},PIN={:?},PIN_EVENT={:?};\n{}",
		classes::LIGHT_SCHEME.as_selector(),
		classes::DARK_SCHEME.as_selector(),
		SchemePin::KEY,
		SchemePin::EVENT,
		include_str!("./color_scheme.js"),
	);
	rsx! {
		<script>{body}</script>
	}
}

#[cfg(all(test, feature = "scene"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::TemplateLoader;

	/// The browser's `preferences` document, the logo designer's favorites,
	/// is an ordinary scene: a favorite loads onto an entity, and an entity
	/// of a type this world never registered is held rather than refused.
	#[beet_core::test]
	fn preferences_load_as_a_scene() {
		// a runtime's world registers `Name`, never the site's own `Logo`
		let mut world = world_ext::ui_app()
			.add_plugins(material::MaterialStylePlugin)
			.register_type::<Name>()
			.world_mut()
			.xmap(core::mem::take);
		let body = MediaType::Json
			.deserialize::<SceneBody>(
				br##"{
				"$type": "org.beet.scene#body",
				"entities": {
					"0": {
						"org.beet.vnd.bevyecs#name": "chunky",
						"org.beet.site#logo": { "gap": 0.3 }
					}
				}
			}"##,
			)
			.unwrap();
		let spawned = TemplateLoader::new(&mut world).load_body(&body).unwrap();
		let favorite = world.entity(spawned[0]);
		favorite.get::<Name>().unwrap().as_str().xpect_eq("chunky");
		favorite
			.get::<Unregistered>()
			.unwrap()
			.contains("org.beet.site#logo")
			.xpect_true();
	}
}
