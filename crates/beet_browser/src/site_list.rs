use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Every site this extension may be shared, each with a button that shares it
/// or takes it back, by the scene's [`TakeBackSite`] route:
///
/// ```bsx
/// <SiteList take_back="sites/take-back"/>
/// ```
///
/// A browser shares one only from a click on one of the extension's own pages,
/// so `panel.js` asks as a button holding `data-share` is clicked, and the user
/// answers the browser's own prompt.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(SiteList::show))]
pub struct SiteList {
	/// The path of the [`TakeBackSite`] a site is taken back at.
	pub take_back: FwdPath,
}

impl SiteList {
	/// Fill a list with the sites as they are now, on add since each request
	/// adds its own.
	fn show(entity: &mut EntityCommands) {
		entity.queue(|mut entity: EntityWorldMut| -> Result {
			let take_back = &entity.get_or_else::<Self>()?.take_back;
			if take_back.is_empty() {
				bevybail!(
					"`<SiteList/>` posts nowhere: give `take_back` the path of the scene's `{{TakeBackSite}}` route"
				);
			}
			let take_back = take_back.with_leading_slash();
			let rows = entity.world_scope(|world| {
				world
					.with_state::<(Query<&BrowserExtension>, Query<&SharedSites>), _>(
						|(extensions, shared)| {
							extensions
								.iter()
								.flat_map(|extension| extension.sites.iter())
								.map(|site| {
									let held = shared
										.iter()
										.any(|shared| shared.holds(site));
									Self::row(site, held, &take_back)
								})
								.collect::<Vec<_>>()
						},
					)
			});
			entity.with_child(rsx! { <ul>{rows}</ul> });
			Ok(())
		});
	}

	fn row(
		site: &SitePattern,
		held: bool,
		take_back: &str,
	) -> impl Bundle + use<> {
		let share = (!held).then(|| {
			rsx! {
				<button
					type="button"
					data-share={site.to_string()}
					{Classes::new([classes::BTN, classes::BTN_FILLED])}
				>"Share"</button>
			}
		});
		let take_back = held.then(|| {
			rsx! {
				<form method="post" action={take_back.to_string()}>
					<input type="hidden" name="site" value={site.to_string()}/>
					<button {Classes::new([classes::BTN, classes::BTN_OUTLINED])}>"Take back"</button>
				</form>
			}
		});
		let host = site.host().to_string();
		rsx! { <li><span>{host}</span>{share}{take_back}</li> }
	}
}

/// Gives up a site shared with this extension, and answers the panel's first
/// page. What was kept of it goes as the browser says that it has
/// ([`SharedSites`]).
///
/// ```bsx
/// <Route path="sites/take-back" {TakeBackSite}/>
/// ```
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn TakeBackSite(
	/// The site's match pattern, ie `https://www.example.org/*`.
	#[param]
	site: SitePattern,
	_cx: ActionContext<RequestParts>,
) -> Result<Response> {
	TakeBackSite::take_back(&site).await?;
	Response::see_other("/").xok()
}

impl TakeBackSite {
	#[cfg(target_arch = "wasm32")]
	pub(crate) async fn take_back(site: &SitePattern) -> Result {
		let site = site.clone();
		// a browser's promise stays on its one thread
		match send_wrapper::SendWrapper::new(async move {
			crate::extension::ExtensionApi::take_back(site.as_str()).await
		})
		.await?
		{
			true => Ok(()),
			false => bevybail!("the browser would not take that site back"),
		}
	}

	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) async fn take_back(site: &SitePattern) -> Result {
		bevybail!("{site} is shared with an extension, and this is not one")
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_router::prelude::*;

	/// Each request shows the sites as they are now, one to share and one to
	/// take back.
	#[beet_core::test]
	async fn shows_the_sites_as_they_are() {
		let [garden, market] =
			["https://garden.example/*", "https://*.market.example/*"]
				.map(SitePattern::new);
		let mut world =
			(AsyncPlugin, RouterPlugin, ExtensionPlugin).into_world();
		world.spawn(BrowserExtension {
			sites: vec![garden.clone(), market],
			..default()
		});
		let browser = world.spawn(SharedSites::default()).id();
		let router = world
			.spawn((Router::with_defaults(), children![
				render_action::fixed_func_route(
					"",
					|| rsx! { <SiteList take_back="sites/take-back"/> }
				)
			]))
			.id();
		let mut page = async |shared: Vec<SitePattern>| {
			world.entity_mut(browser).insert(SharedSites(shared));
			world
				.entity_mut(router)
				.exchange(Request::get("/"))
				.await
				.unwrap_str()
				.await
		};
		page(vec![])
			.await
			.xpect_contains("data-share=\"https://garden.example/*\"")
			.xpect_contains("data-share=\"https://*.market.example/*\"")
			.xnot()
			.xpect_contains("Take back");
		page(vec![garden])
			.await
			.xpect_contains("Take back")
			.xpect_contains("action=\"/sites/take-back\"")
			.xpect_contains("data-share=\"https://*.market.example/*\"")
			.xnot()
			.xpect_contains("data-share=\"https://garden.example/*\"");
	}
}
