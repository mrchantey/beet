use beet_core::prelude::*;

/// Declares the browser this runtime is an extension of, landing a
/// [`Browser`](beet_net::prelude::Browser) on its entity, its children the tabs
/// open on the sites shared with the extension, and those sites beside it
/// ([`SharedSites`](crate::prelude::SharedSites)). Anywhere but in an extension it
/// is inert.
///
/// ```bsx
/// <ExtensionBrowser bx:ref="browser"/>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = on_add)]
pub struct ExtensionBrowser;

#[cfg(target_arch = "wasm32")]
fn on_add(mut world: DeferredWorld, cx: HookContext) {
	use crate::extension::KnownSites;
	use crate::prelude::SharedSites;
	use beet_net::prelude::*;
	if crate::prelude::ExtensionTabs::is_available() {
		let known = KnownSites::default();
		world
			.commands()
			.entity(cx.entity)
			.insert((
				Browser::new(crate::prelude::ExtensionTabs::new(known.clone())),
				SharedSites::default(),
			))
			.queue_async(async move |browser| {
				SharedSites::follow(browser, known).await
			});
	}
}

#[cfg(not(target_arch = "wasm32"))]
fn on_add(_world: DeferredWorld, _cx: HookContext) {}
