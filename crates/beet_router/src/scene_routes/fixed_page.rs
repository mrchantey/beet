//! The persistent page route: one live tree, served request after request.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Marks a [`Route`] whose declared children *are* the page: one live tree,
/// built once and served by every request, rather than rebuilt per request.
///
/// Every other page route ([`render_action`], [`ScenePage`], [`PrefabPage`])
/// spawns a fresh tree per request and despawns it after render. A `FixedPage` instead makes the
/// route entity its own [`PageRoot`] with no [`DespawnAfterRender`], so the tree
/// its children form outlives the response:
///
/// ```bsx
/// <Route path="/" {FixedPage}>
///     <ThreadView {ThreadRef($entity:thread)}/>
/// </Route>
/// ```
///
/// Persistence is what makes such a page *reactive*: a system writing into the
/// live tree (a thread projection, a document sync) is seen by the next render,
/// and a `$entity:thread`-style entity reference resolves once at entry build rather
/// than per request. An ancestor layout still wraps it per request, transcluding
/// the fixed tree by reference (see [`Layout`]).
///
/// # One surface only
///
/// The tree is shared by every surface viewing the route, widget state
/// included, so two terminals on it share one `<input>`, scroll offset and
/// focus. A page each surface has its own of is a [`PrefabPage`].
///
/// It is shown to them all alike too: once anybody but whoever runs this process
/// has asked for it, it shows what anyone may read, in the operator's own
/// terminal as well, so a page of something not everybody reads is a
/// [`PrefabPage`].
///
/// The route action hands back the route entity itself as the render root,
/// whatever the request.
#[action(exchange)]
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(FixedPage::insert_page_root))]
pub async fn FixedPage(cx: ActionContext<Request>) -> Result<PageRequest> {
	PageRequest(cx.id()).xok()
}

impl FixedPage {
	/// Make the route its own render root with nothing to clean up after render,
	/// the one difference from a per-request page, marked [`PersistentPage`].
	///
	/// Runs on add rather than per request so the tree is a [`RouteQuery`]
	/// boundary from the moment it is spawned, and so a render never mutates the
	/// route to serve it.
	pub(crate) fn insert_page_root(entity: &mut EntityCommands) {
		entity.insert((
			PageRoot,
			DespawnAfterRender::default(),
			PersistentPage::default(),
		));
	}
}

/// Marks a route whose page is one live tree every request is served from
/// ([`FixedPage`]): what a check scans as it stands rather than requesting,
/// since its action may move what every surface viewing it shares.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct PersistentPage {
	/// Whether anybody but whoever runs this process has asked for it, after
	/// which it shows what anyone may read
	/// ([`PageCaller`](beet_net::prelude::PageCaller)).
	pub(crate) is_shared: bool,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// A router serving one `FixedPage` route whose page is a `<p>`. Returns the
	/// router root.
	fn spawn_router(world: &mut World) -> Entity {
		world
			.spawn((Router, children![(route::new("", FixedPage), children![
				rsx! { <p>"page body"</p> }
			])]))
			.flush()
	}

	async fn get(world: &mut World, root: Entity, path: &str) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path))
			.await
			.unwrap_str()
			.await
	}

	/// The one tree serves every request: two exchanges render the same body and
	/// the entity count is unchanged, where a per-request route would rebuild.
	#[beet_core::test]
	async fn persists_across_requests() {
		let mut world = router_world();
		let root = spawn_router(&mut world);

		get(&mut world, root, "").await.xpect_contains("page body");
		let baseline = world.iter_entities().count();
		get(&mut world, root, "").await.xpect_contains("page body");
		world.iter_entities().count().xpect_eq(baseline);
	}

	/// The rendered tree is the *live* one: a write into the page between two
	/// requests shows up in the second, which is the whole point of a fixed page.
	#[beet_core::test]
	async fn renders_the_live_tree() {
		let mut world = router_world();
		let root = spawn_router(&mut world);
		get(&mut world, root, "").await.xpect_contains("page body");

		// mutate the live `<p>`'s text node in place
		let text = world
			.query_once::<(Entity, &Value)>()
			.into_iter()
			.find(|(_, value)| value.as_str().ok() == Some("page body"))
			.map(|(entity, _)| entity)
			.unwrap();
		world.entity_mut(text).insert(Value::new("edited body"));

		get(&mut world, root, "")
			.await
			.as_str()
			.xpect_contains("edited body")
			.xnot()
			.xpect_contains("page body");
	}

	/// The markup form: a `<Route>`'s declared children fill its slot, which
	/// collapses, so they end up direct children of the route entity and render
	/// as the page. Several children need no wrapper.
	#[beet_core::test]
	async fn serves_route_template_children() {
		let mut world = router_world();
		let root = world.spawn(Router).flush();
		// the route builds through the template substrate (so `<Route>`'s slot
		// resolves) directly into its place under the router
		world
			.spawn_template(Snippet::from_bundle((ChildOf(root), rsx! {
				<Route path="" {FixedPage}>
					<p>"first"</p>
					<p>"second"</p>
				</Route>
			})))
			.unwrap();

		get(&mut world, root, "")
			.await
			.as_str()
			.xpect_contains("first")
			.xpect_contains("second");
	}

	/// A layout wraps the fixed page per request, transcluding the shared tree by
	/// reference: the layout is ephemeral, the page survives it.
	#[beet_core::test]
	async fn survives_its_layout() {
		#[template]
		fn FixedShell() -> impl Bundle {
			rsx! { <html><body><main><slot/></main></body></html> }
		}
		let mut app = App::new().with_plugins((AsyncPlugin, RouterPlugin));
		app.install_types::<FixedShell>();
		let world = app.world_mut();
		let root = world
			.spawn((Router, Layout::of::<FixedShell>(), children![(
				route::new("", FixedPage),
				children![rsx! { <p>"page body"</p> }]
			)]))
			.flush();

		let first = get(world, root, "").await;
		let second = get(world, root, "").await;
		second.as_str().xpect_contains("<p>page body</p>");
		first.xpect_eq(second);
	}
}
