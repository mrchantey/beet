use crate::prelude::*;
use beet::prelude::*;

/// Renders a package's pages once, in process, through its own router and
/// layouts ([`PageRender`]), and exits: no server, nothing left bound. The
/// package loads as `check` loads it, from its directory or a release
/// (`--package-store=at://..`).
///
/// `--route` names one page, answered on stdout in the format the request
/// accepts, a path matching nothing refused with the route it most plausibly
/// misspells. A glob, or no `--route`, sweeps every public page it matches
/// ([`RouteTree::public_pages`]), writing each to `<out>/<route>.<ext>` (the
/// home page `index`) and answering the list written.
///
/// A review renders as `--accept=text/vnd.beet.charcell` (plain charcell,
/// [`MediaType::Charcell`]) at a fixed `--cols` with `--island-fallbacks`, so
/// the same commit renders the same bytes on every machine, offline included:
///
/// ```sh
/// beet render examples/beetmania --route=/recipes/borscht --accept=text/markdown
/// beet render examples/beetmania --accept=text/vnd.beet.charcell --cols=80 --island-fallbacks
/// beet render examples/beetmania --route="recipes/*" --out=/tmp/recipes
/// ```
#[action(route = "render/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RenderPackage(
	/// The page to render, ie `--route=/recipes/borscht`, or a glob of
	/// public pages to sweep, ie `--route="recipes/*"`; unset, every public
	/// page.
	#[param]
	route: Option<String>,
	/// The width a charcell render lays out at, in columns; unset, the
	/// terminal's.
	#[param]
	cols: Option<u32>,
	/// Show each server island's fallback rather than fetch its content.
	#[param]
	island_fallbacks: bool,
	/// The directory a sweep writes into, default `<package>-render` in the
	/// working directory.
	#[param]
	out: Option<SmolPath>,
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let package_path = package_arg(&cx.input)?;
	let root = package_params.load(&cx.caller, &package_path).await?;
	let router = cx
		.world()
		.with(move |world: &mut World| {
			world.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
		})
		.await??;
	let router = cx.world().entity(router);
	let render = PageRender::new(cx.input.accept())
		.with_cols(cols)
		.with_island_fallbacks(island_fallbacks);
	let route = route.map(|route| route.trim_start_matches('/').to_string());

	// one page answers on stdout
	if let Some(route) = route.as_ref().filter(|route| !route.contains('*')) {
		let bytes = render.render(&router, &FwdPath::new(route)?).await?;
		return Response::ok().with_media(bytes).xok();
	}

	// a sweep writes every public page it matches
	let filter = route
		.map(|glob| GlobFilter::default().with_include(&glob))
		.unwrap_or_default();
	let is_prod = BootstrapConfig::get().is_prod();
	let paths = cx
		.world()
		.with(move |world: &mut World| -> Result<_> {
			RouteTree::of(world, root)?
				.public_pages(world, is_prod)
				.xok()
		})
		.await?
		.into_iter()
		.filter(|path| filter.passes(path.as_str()))
		.collect::<Vec<_>>();
	if paths.is_empty() {
		bevybail!("no public page matched, nothing to render");
	}
	let out = match out {
		Some(out) => AbsPath::new(out)?,
		None => {
			AbsPath::new(format!("{}-render", package_name(&package_path)?))?
		}
	};
	let mut written = String::new();
	for path in paths {
		let bytes = render.render(&router, &path).await?;
		let name = match path.as_str() {
			"" => "index",
			path => path,
		};
		let ext = bytes.media_type().extension().unwrap_or("txt");
		let file = out.join(format!("{name}.{ext}"));
		fs_ext::write_async(&file, bytes.bytes()).await?;
		written.push_str(&format!("{file}\n"));
	}
	Response::ok_text(written).xok()
}

#[cfg(test)]
mod test {
	use super::*;

	/// `args` run through a host carrying only the [`RenderPackage`] route in
	/// `world`, accepting `accept` as a `CliServer` reads `--accept` into the
	/// header.
	async fn call(
		world: &mut World,
		args: &str,
		accept: MediaType,
	) -> Response {
		let host = world.spawn((Router, children![RenderPackage])).id();
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![accept]),
			)
			.await
			.unwrap()
	}

	/// [`call`] in a fresh world.
	async fn run(args: &str, accept: MediaType) -> Response {
		call(&mut crate::commands::render_world(), args, accept).await
	}

	fn beetmania() -> AbsPath {
		AbsPath::new_workspace_rel("examples/beetmania").unwrap()
	}

	/// One page renders as plain charcell holding its heading, byte identical
	/// twice, and laid out at the width asked rather than the terminal's.
	#[beet::test]
	async fn renders_one_page_as_plain_charcell() {
		let render = async |cols: u32| {
			run(
				&format!(
					"render {} --route=/recipes/borscht --cols={cols} \
					 --island-fallbacks",
					beetmania()
				),
				MediaType::Charcell,
			)
			.await
			.unwrap_str()
			.await
		};
		let first = render(60).await;
		// a heading paints fullwidth
		first
			.clone()
			.xpect_contains("Ｂｏｒｓｃｈｔ")
			.xnot()
			.xpect_contains("\x1b");
		first
			.lines()
			.all(|row| row.chars().count() <= 60)
			.xpect_true();
		render(60).await.xpect_eq(first.clone());
		(render(100).await != first).xpect_true();
	}

	/// A post's comments island shows its fallback, the link to reply, and
	/// fetches nothing, so a review renders it offline.
	#[beet::test]
	async fn renders_a_post_offline_with_its_island_fallback() {
		run(
			&format!(
				"render {} --route=/blog/welcome-to-beetmania \
				 --island-fallbacks",
				beetmania()
			),
			MediaType::Markdown,
		)
		.await
		.unwrap_str()
		.await
		.xpect_contains("Reply on Bluesky");
	}

	/// A path matching no page is refused with the closest route.
	#[beet::test]
	async fn refuses_an_unknown_route() {
		let response = run(
			&format!("render {} --route=/recipes/borsht", beetmania()),
			MediaType::Markdown,
		)
		.await;
		response.status().xpect_eq(StatusCode::NOT_FOUND);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("did you mean `/recipes/borscht`?");
	}

	/// A sweep writes exactly the public pages as plain charcell at 80
	/// columns, each its page golden, and leaves no server running.
	#[beet::test]
	async fn sweeps_every_public_page() {
		let out = TempDir::new().unwrap();
		let mut world = crate::commands::render_world();
		let written = call(
			&mut world,
			&format!(
				"render {} --out={} --cols=80 --island-fallbacks",
				beetmania(),
				out.path()
			),
			MediaType::Charcell,
		)
		.await
		.unwrap_str()
		.await;
		// the pages the route tree lists as public, one file each
		let root = world
			.query_filtered::<Entity, With<LinkedPackage>>()
			.iter(&world)
			.next()
			.unwrap();
		let pages = RouteTree::of(&world, root)
			.unwrap()
			.public_pages(&world, false);
		written.lines().count().xpect_eq(pages.len());
		for page in pages {
			let name = match page.as_str() {
				"" => "index",
				page => page,
			};
			// each page its golden, so a change to one shows in a pull
			// request's diff as the page it changes
			fs_ext::read_to_string(out.path().join(format!("{name}.txt")))
				.unwrap()
				.xpect_snapshot_as(&format!("pages/{name}"));
		}
		world
			.query::<&Running<Response>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
	}
}
