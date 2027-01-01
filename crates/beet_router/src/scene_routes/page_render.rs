//! [`PageRender`], a router's pages rendered once, in process, as a review
//! or an agent reads them.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "style")]
use beet_ui::prelude::CharcellView;
use beet_ui::prelude::ColorSchemeParams;

/// Renders a router's pages once, in process, through its own routes and
/// layouts, as `beet render` does: no server bound, no page held, the same
/// body a client asking for the same media type receives from a scoped
/// render ([`LivePage::scoped`]).
///
/// Every page answers one request shape: its `Accept`, the render params it
/// carries ([`RenderParams`], ie the charcell width `--cols`, and the color
/// scheme), those of its own address ([`with_query`](Self::with_query)) and
/// whether each server island shows its fallback
/// ([`IslandFallbacks`]) rather than fetching its content. With a fixed
/// width and fallbacks a render is the same on every machine, offline
/// included.
///
/// ```
/// # use beet_router::prelude::*;
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let mut world = (AsyncPlugin, RouterPlugin).into_world();
/// let router = world
/// 	.spawn((Router, children![(
/// 		PathPartial::new("about"),
/// 		FixedPage,
/// 		children![rsx! { <p>"beets"</p> }],
/// 	)]))
/// 	.flush();
/// world
/// 	.run_async_local_then(async move |world| {
/// 		PageRender::new(vec![MediaType::Markdown])
/// 			.render(&world.entity(router), &fwd_path!("about"))
/// 			.await
/// 	})
/// 	.await
/// 	.unwrap()
/// 	.to_string()
/// 	.xpect_eq("beets\n");
/// # })
/// ```
#[derive(Debug, Default, Clone)]
pub struct PageRender {
	/// The media types every page is asked for, preferred first.
	accept: Vec<MediaType>,
	/// The params every page is asked with, ie `cols`.
	params: RequestParams,
	/// Show each island's fallback rather than fetch its content.
	island_fallbacks: bool,
}

impl PageRender {
	/// Render pages as the first of `accept` a renderer answers.
	pub fn new(accept: Vec<MediaType>) -> Self {
		Self {
			accept,
			..default()
		}
	}

	/// Lay a charcell render out at `cols` columns.
	pub fn with_cols(mut self, cols: Option<u32>) -> Self {
		if let Some(cols) = cols {
			self.params
				.set("cols", ParamInput::Text(cols.to_string().into()));
		}
		self
	}

	/// Ask every page with each of `params` a render reads, its
	/// [`RenderParams`] or color scheme, the rest dropped, so a command's
	/// own flags never reach a page.
	pub fn with_render_params(mut self, params: &RequestParams) -> Self {
		let declaration =
			ParamsDeclaration::new::<Self, (RenderParams, ColorSchemeParams)>();
		for entry in params.iter().filter(|entry| {
			let root = entry.key.split('.').next().unwrap_or_default();
			declaration.fields().any(|field| field.matches(root))
		}) {
			self.params.push(entry.key.clone(), entry.input.clone());
		}
		self
	}

	/// Ask every page with the params of an address's `query`, all of them, ie
	/// a board's `state=ready`.
	pub fn with_query(mut self, query: &str) -> Self {
		for entry in RequestParams::parse_query(query).iter() {
			self.params.push(entry.key.clone(), entry.input.clone());
		}
		self
	}

	/// Show each server island's fallback rather than fetch its content.
	pub fn with_island_fallbacks(mut self, island_fallbacks: bool) -> Self {
		self.island_fallbacks = island_fallbacks;
		self
	}

	/// The request a page at `path` is rendered for.
	fn request(&self, path: &FwdPath) -> Request {
		let mut request = Request::get(path.with_leading_slash())
			.with_header::<header::Accept>(self.accept.clone());
		for entry in self.params.iter() {
			request
				.params_mut()
				.push(entry.key.clone(), entry.input.clone());
		}
		if self.island_fallbacks {
			IslandFallbacks::insert(&mut request);
		}
		request
	}

	/// The page at `path` in the url space `router` heads, rendered once and
	/// released.
	///
	/// ## Errors
	/// Errors with a `404` naming the closest route when no route matches
	/// `path`, a `406` when no renderer answers the request's `Accept`, and
	/// as the page's build does.
	pub async fn render(
		&self,
		router: &AsyncEntity,
		path: &FwdPath,
	) -> Result<MediaBytes> {
		let request = self.request(path);
		Self::require_route(router, path).await?;
		let media_type =
			LivePage::negotiate(router.world(), request.parts()).await?;
		LivePage::scoped(router, request, async move |live| {
			live.render(&media_type).await
		})
		.await
	}

	/// The page at `path` painted into its charcell cells and read as a
	/// view ([`CharcellView`]), as [`render`](Self::render) does plain
	/// charcell, so two renders compare by glyph and by color.
	///
	/// ## Errors
	/// Errors as [`render`](Self::render) does.
	#[cfg(feature = "style")]
	pub async fn view(
		&self,
		router: &AsyncEntity,
		path: &FwdPath,
	) -> Result<CharcellView> {
		Self::require_route(router, path).await?;
		let request = Self {
			accept: vec![MediaType::Charcell],
			..self.clone()
		}
		.request(path);
		LivePage::scoped(router, request, async move |live| {
			live.paint().await.map(|buffer| buffer.view())
		})
		.await
	}

	/// Refuse `path` where no route in the url space `router` heads
	/// matches it ([`not_found`](Self::not_found)).
	async fn require_route(router: &AsyncEntity, path: &FwdPath) -> Result {
		let segments = path.segments().into_iter().map(SmolStr::new).collect();
		match LivePage::find_route(router, segments).await? {
			Some(_) => Ok(()),
			None => Err(Self::not_found(router, path).await.into()),
		}
	}

	/// The refusal of `path`, which matches no route: a `404` naming the
	/// route it most plausibly misspells.
	async fn not_found(router: &AsyncEntity, path: &FwdPath) -> HttpError {
		let segments = path
			.segments()
			.into_iter()
			.map(SmolStr::new)
			.collect::<Vec<_>>();
		let closest = router
			.with_state::<AncestorQuery<&RouteTree>, _>(move |entity, trees| {
				trees
					.get(entity)
					.ok()
					.and_then(|tree| tree.closest(&segments))
					.xok::<BevyError>()
			})
			.await
			.ok()
			.and_then(|found| found.ok())
			.flatten();
		let path = path.with_leading_slash();
		HttpError::new(StatusCode::NOT_FOUND, match closest {
			Some(closest) => {
				format!("no page at `{path}`, did you mean `/{closest}`?")
			}
			None => format!("no page at `{path}`"),
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A router with one page holding an island, and the router.
	fn island_page() -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((Router, children![
				rsx! { <ServerIslands/> },
				render_action::fixed_func_route("recipes/borscht", || {
					rsx! {
						<p>"Borscht"</p>
						<ServerIsland
							name="comments"
							content={|| rsx! { <p>"live replies"</p> }}
							fallback={|| rsx! { <p>"Reply on Bluesky"</p> }}
						/>
					}
				}),
			]))
			.flush();
		(world, router)
	}

	/// `render` over the island page with `page`.
	async fn render(
		world: &mut World,
		router: Entity,
		page: PageRender,
		path: FwdPath,
	) -> Result<String> {
		world
			.run_async_local_then(async move |world| {
				page.render(&world.entity(router), &path).await
			})
			.await
			.map(|bytes| bytes.to_string())
	}

	/// An island's fallback stands in for its content when asked, so nothing
	/// live is fetched, and its content renders inline otherwise.
	#[beet_core::test]
	async fn renders_island_fallbacks() {
		let (mut world, router) = island_page();
		let page = PageRender::new(vec![MediaType::Markdown]);
		render(
			&mut world,
			router,
			page.clone().with_island_fallbacks(true),
			fwd_path!("recipes/borscht"),
		)
		.await
		.unwrap()
		.xpect_contains("Reply on Bluesky")
		.xnot()
		.xpect_contains("live replies");
		render(&mut world, router, page, fwd_path!("recipes/borscht"))
			.await
			.unwrap()
			.xpect_contains("live replies")
			.xnot()
			.xpect_contains("Reply on Bluesky");
	}

	/// A path matching no route is a `404` naming the route it misspells.
	#[beet_core::test]
	async fn refuses_an_unknown_path_with_a_suggestion() {
		let (mut world, router) = island_page();
		render(
			&mut world,
			router,
			PageRender::new(vec![MediaType::Markdown]),
			fwd_path!("recipes/borsht"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("did you mean `/recipes/borscht`?");
	}
}
