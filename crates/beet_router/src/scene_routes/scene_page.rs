//! A package document served as a page: [`ScenePage`] activates the
//! document's scene per request from its cached prefab, its root carrying the
//! components the document declares there, so a widget reading the render
//! root finds the page's metadata.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Serves the document at `document` of the package linked above the route,
/// its scene activated onto a fresh root per request as a transient use
/// ([`InstanceTemplate::transient`]): fetched once with its load set, held as
/// a prefab and never parsed again, and despawned with the root after its
/// render. What a [`RoutesFolder`] spawns per row.
///
/// ```bsx
/// <Route path="guide" {ScenePage{document:"guide.md"}}/>
/// ```
#[action(route)]
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ScenePage(
	/// The document, a path in the package.
	#[field]
	document: FwdPath,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	let caller = cx.caller.clone();
	ScenePage::serve(&caller, cx.take(), document).await
}

impl ScenePage {
	/// Serve the package document at `document`.
	pub fn new(document: impl Into<FwdPath>) -> Self {
		Self {
			document: document.into(),
		}
	}

	/// Activate `document` onto a fresh render root for `request` to
	/// `caller`, the route serving it, carrying the request's extensions and
	/// body ([`RequestContext::extensions`], [`RequestContext::body`]).
	pub(crate) async fn serve(
		caller: &AsyncEntity,
		request: Request,
		document: FwdPath,
	) -> Result<PageRequest> {
		let route = caller.id();
		let parts = request.parts().clone();
		let extensions = request.extensions.clone();
		let body = RequestContext::read_body(request).await?;
		let linked = caller
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)
			})
			.await??;
		// the page's load set is held before it builds, so its instances build with
		// it, under the request's context
		let prefab = linked
			.prefab(&caller.world(), &DocPath::from(document))
			.await?;
		// activated onto a fresh entity per request, never the route node
		// itself. The route node is persistent and shared: it serves http
		// alongside many live TUI surfaces (one per SSH session), and the live
		// path keeps each rendered tree alive, so building into the node would
		// make every surface transclude the one shared content.
		caller
			.world()
			.with(move |world: &mut World| -> Result<PageRequest> {
				// anchored at its route, so the page reads its store, package
				// and theme
				let content = world.spawn(ScopeAnchor(route)).id();
				let cx =
					RequestContext::of_route(world, parts, content, route)?
						.with_extensions(extensions)
						.with_body(body);
				// the page is a request scoped render like the layout around
				// it, so its own build gets the same context: that is what lets
				// a route aware widget (`<FolderIndex/>`) live in the CONTENT
				// rather than only in a layout, where it would have no request
				// to read.
				let built = RequestContextStack::scoped(world, cx, |world| {
					world
						.entity_mut(content)
						.insert_template(InstanceTemplate::transient(prefab))?;
					// the instances its build queued land inside the scope, so a
					// `RequestProps` among them captures this request
					world.flush();
					Ok(())
				});
				if let Err(err) = built {
					world.entity_mut(content).despawn();
					return Err(err);
				}
				// the tree is extended once, whatever its format, ie styled
				let _ = world.try_run_schedule(PostParseTree);
				PageRoot::insert(&mut world.entity_mut(content), vec![content]);
				Ok(PageRequest(content))
			})
			.await
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A page whose root is an instance, of a document holding an instance
	/// of its own, renders: the instance built onto the page's root authors
	/// what it nests without authoring itself.
	#[beet_core::test]
	async fn a_page_rooted_in_an_instance_renders() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			(
				"Card.bsx",
				"<StringField name=\"title\"/><h2>{$prop:title}</h2>",
			),
			(
				"Layout.bsx",
				r#"<main><Instance document="./Card" props={{title:"Hi"}}/></main>"#,
			),
			("page.bsx", r#"<Instance document="./Layout"/>"#),
			(
				"main.bsx",
				r#"<Router><Route path="page" {ScenePage{document:"page.bsx"}}/></Router>"#,
			),
		])
		.await;
		world
			.entity_mut(root)
			.exchange(
				Request::get("page")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_contains("<main><h2>Hi</h2></main>");
	}
}
