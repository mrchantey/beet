//! A store file served as a page: [`BlobPage`] parses the file's bytes into a
//! fresh tree per request, its root carrying the components the document
//! declares there, so a widget reading the render root finds the page's
//! metadata whether or not any scan discovered the file.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use std::sync::Arc;

/// Serves the file at `path` in the nearest ancestor [`BlobStore`], parsed
/// into a render tree per request. The file is the route's [`Blob`], derived
/// from `path` like any [`BlobPath`], so an edit to it marks the route changed
/// (see [`refresh_changed_routes`]).
#[action(route)]
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::component_hook(|page: &BlobPage| BlobPath::derive(&page.path)))]
pub async fn BlobPage(
	/// The store-relative path of the file this route serves.
	#[field]
	path: FwdPath,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	// the route's blob, resolved from the nearest ancestor store; absent is an
	// error, never an implicit filesystem store (there is none on wasm).
	let blob = cx
		.caller
		.get::<Blob, _>(Blob::clone)
		.await
		.ok()
		.ok_or_else(|| {
			bevyhow!(
				"`{path}` has no store: `BlobPage` reads through the nearest \
				 ancestor `BlobStore`, which is missing"
			)
		})?;
	BlobPage::serve(
		&cx.caller,
		cx.input.parts().clone(),
		LiveSurface::of(&cx.input),
		blob,
	)
	.await
}

impl BlobPage {
	/// Serve the store file at `path`.
	pub fn new(path: impl Into<FwdPath>) -> Self { Self { path: path.into() } }

	/// Parses `blob` into a fresh render root for the request `parts` to
	/// `caller`, the route serving it, built for `surface`
	/// ([`RequestContext::surface`]).
	pub(crate) async fn serve(
		caller: &AsyncEntity,
		parts: RequestParts,
		surface: Option<Entity>,
		blob: Blob,
	) -> Result<PageRequest> {
		// the in-tree route anchor and the request being served, threaded into the
		// render context the content builds under (below)
		let route = caller.id();
		let bytes = blob.get_media().await?;
		// the package the page's references resolve in and its uses bind to,
		// a detached tree carrying its own, and the component its unsectioned
		// metadata declares
		let (package, linked, frontmatter_type) = caller
			.with_state::<(
				PackageFilesQuery,
				LinkedPackageQuery,
				FrontmatterTypeQuery,
			), _>(|entity, (packages, linked, types)| {
				Ok::<_, BevyError>((
					packages.get(entity)?,
					linked.get(entity).ok(),
					types.get(entity),
				))
			})
			.await??;
		let path = package.path_of(&blob);
		let template = caller
			.world()
			.with({
				let path = path.clone();
				move |world: &mut World| -> Result<DynamicTemplate> {
					let source = DocParsers::of(world)
						.with_metadata_type(frontmatter_type)
						.read(&bytes, Some(&path))?;
					DynamicTemplate::read(world, Arc::new(source))
				}
			})
			.await?;
		// the page's load set is held before it builds, so its uses build
		// with it, under the request's context; a tree no package record was
		// linked to, or a page the compile read as a plain file, has nothing
		// to load, and a use in it fails naming why
		if let Some(linked) =
			linked.filter(|linked| linked.package().is_document(&path))
		{
			linked.load(&caller.world(), &path).await?;
		}
		// parse into a fresh entity per request, never the route node itself. The route
		// node is persistent and shared: it serves http alongside many live TUI surfaces
		// (one per SSH session), and the live path keeps each rendered tree alive. Parsing
		// into the node would make every surface transclude the one shared content, so a
		// second session navigating here doubles the body on every surface bound to it.
		// The fresh tree is a self-referential render root, ephemeral and despawned after
		// render, exactly like the per-request `spawn_render_step` content.
		caller
			.world()
			.with(move |world: &mut World| -> Result<PageRequest> {
				let content = world.spawn_empty().id();
				PageRoot::carry(world, route, content);
				let cx =
					RequestContext::of_route(world, parts, content, route)?
						.with_surface(surface);
				// the page is a request-scoped render like the layout around it, so
				// its own build gets the same context: that is what lets a route-aware
				// widget (`<RouteIndex/>`) live in the CONTENT rather than only in a
				// layout, where it would have no request to read.
				RequestContextStack::scoped(
					world,
					cx,
					|world| -> Result<PageRequest> {
						let mut entity = world.entity_mut(content);
						template.build_document(&mut entity)?;
						PageRoot::insert(&mut entity, vec![content]);
						Ok(PageRequest(content))
					},
				)
			})
			.await
	}
}
