use crate::prelude::*;
use beet::prelude::*;

/// Renders a package's pages once, in process, through its own router and
/// layouts ([`PageRender`]), and exits: no server, nothing left bound. The
/// package loads as `check` loads it, from its folder or a release
/// (`--package-store=at://..`).
///
/// `--route` names one page, by its address as a browser writes it, its
/// `?query` included, answered on stdout in the format the request accepts, a
/// path matching nothing refused with the route it most plausibly
/// misspells. A glob, or no `--route`, sweeps every public page it matches
/// ([`RouteTree::public_pages`]), writing each to `<out>/<route>.<ext>` (the
/// home page `index`) and answering the list written. `--document` renders
/// one document of the package instead of a page, built beneath its root
/// and reading what applies at its router, so it wears the theme a site
/// declares there.
///
/// A review renders as `--accept=text/vnd.beet.charcell` (plain charcell,
/// [`MediaType::Charcell`]) at a fixed `--cols` with `--island-fallbacks`, so
/// the same commit renders the same bytes on every machine, offline included.
/// `--accept=image/png` draws the page's or document's picture, its
/// outermost `<svg>`, at `--time` of its timeline, or a sheet of instants
/// ([`TimelineFrameParams`]), and `--accept=image/svg+xml` writes it as an
/// animated svg, in the form `--svg-animation` names
/// ([`SvgAnimationParams`]):
///
/// ```sh
/// beet render examples/beetmania --route=/recipes/borscht --accept=text/markdown
/// beet render . --route="/issues?show=leaves&state=ready" --root=main
/// beet render examples/beetmania --accept=text/vnd.beet.charcell --cols=80 --island-fallbacks
/// beet render examples/beetmania --route="recipes/*" --out=/tmp/recipes
/// beet render examples/beetmania --document=logo.bsx --accept=image/png --time=1.2s > logo.png
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RenderPackage(
	/// The page to render, ie `--route=/recipes/borscht` or
	/// `--route="/issues?state=ready"`, or a glob of
	/// public pages to sweep, ie `--route="recipes/*"`; unset, every public
	/// page.
	#[param]
	route: Option<String>,
	/// A document of the package to render instead of a page, ie
	/// `--document=logo.bsx`.
	#[param]
	document: Option<String>,
	/// Show each server island's fallback rather than fetch its content.
	#[param]
	island_fallbacks: bool,
	/// The directory a sweep writes into, default `<package>-render` in the
	/// working directory.
	#[param]
	out: Option<SmolPath>,
	// declared so `--help` lists what a render reads and a strict url space
	// takes it, each forwarded to the page by `PageRender`
	_render: Params<RenderParams>,
	_scheme: Params<ColorSchemeParams>,
	package: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let root = package.load(&cx.caller).await?;
	let router = cx
		.world()
		.with(move |world: &mut World| {
			world.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
		})
		.await;

	// one document answers on stdout
	if let Some(document) = document {
		if route.is_some() {
			bevybail!(
				"`--route` and `--document` each name what to render, pass one"
			);
		}
		let router = router.ok().and_then(Result::ok).unwrap_or(root);
		let rendered = DocumentRender::new(DocPath::parse(&document)?)
			.with_parent(root)
			.with_scope(router)
			.render(&cx.world(), [cx.input.clone()])
			.await?;
		return Response::ok()
			.with_media(rendered.media.into_iter().next().unwrap_or_default())
			.xok();
	}

	let router = cx.world().entity(router??);
	let render = PageRender::new(cx.input.accept())
		.with_render_params(cx.input.params())
		.with_island_fallbacks(island_fallbacks);
	let route = route.map(|route| route.trim_start_matches('/').to_string());

	// one page answers on stdout
	if let Some(route) = route.as_ref().filter(|route| !route.contains('*')) {
		let (path, query) = route.split_once('?').unwrap_or((route, ""));
		let bytes = render
			.with_query(query)
			.render(&router, &FwdPath::new(path)?)
			.await?;
		return Response::ok().with_media(bytes).xok();
	}

	// a sweep writes every public page it matches
	let filter = route
		.map(|glob| GlobFilter::default().with_include(&glob))
		.unwrap_or_default();
	let paths = cx
		.world()
		.with(move |world: &mut World| -> Result<_> {
			RouteTree::of(world, root)?.public_pages(world).xok()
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
		None => AbsPath::new(format!("{}-render", package.name()?))?,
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
		let host = world
			.spawn((Router, children![route::new("render", RenderPackage)]))
			.id();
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

	/// A page is named by its whole address, its query asking what the page
	/// reads.
	#[beet::test]
	async fn renders_an_address_with_its_query() {
		let render = async |route: &str| {
			run(
				&format!(
					"render {} --route={route} --island-fallbacks",
					beetmania()
				),
				MediaType::Charcell,
			)
			.await
			.unwrap_str()
			.await
		};
		let narrow = render("/recipes/borscht --cols=40").await;
		render("/recipes/borscht?cols=40")
			.await
			.xpect_eq(narrow.clone());
		(render("/recipes/borscht?cols=90").await != narrow).xpect_true();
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
		let pages = RouteTree::of(&world, root).unwrap().public_pages(&world);
		written.lines().count().xpect_eq(pages.len());
		// a footer names the year it is drawn in, which no golden outlasts
		let copyright =
			|year: &dyn core::fmt::Display| format!("© Beetmania {year}");
		let this_year = copyright(&Date::today().civil().0);
		for page in pages {
			let name = match page.as_str() {
				"" => "index",
				page => page,
			};
			// each page its golden, so a change to one shows in a pull
			// request's diff as the page it changes
			fs_ext::read_to_string(out.path().join(format!("{name}.txt")))
				.unwrap()
				.replace(&this_year, &copyright(&"YEAR"))
				.xpect_snapshot_as(&format!("pages/{name}"));
		}
		world
			.query::<&Running<Response>>()
			.iter(&world)
			.count()
			.xpect_eq(0);
	}

	/// A package drawing one picture, `logo.bsx`, beside a router serving it
	/// as its `logo` page in a layout, with an `about` page holding no
	/// picture, its text in a face it declares, and `grow.bsx`, a dot whose
	/// fill a tween turns from black to white over its first second, served as
	/// its `grow` page too, in a temporary directory.
	#[cfg(feature = "vector")]
	fn picture_package() -> TempDir {
		let dir = TempDir::new().unwrap();
		let logo = r##"<ShapeView size=[2, 2]><CircleShape radius=0.8 {Fill{paint: "#006C4F"}}/></ShapeView>"##;
		let grow = r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.8 bx:ref="dot" {Fill{paint: "#000000"}}/>
</ShapeView>
<Tween field="Fill.paint" to="#FFFFFF" duration="1s"
	ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:dot))}/>"##;
		for (path, content) in [
			(
				"main.bsx",
				r#"<Router {Layout(Document("Layout.bsx"))}>
	<FontFace family="Inter" src=["fonts/inter.ttf"]/>
	<RoutesFolder src="routes"/>
</Router>"#,
			),
			("logo.bsx", logo),
			("grow.bsx", grow),
			("routes/logo.bsx", logo),
			("routes/grow.bsx", grow),
			("routes/about.md", "# About"),
			(
				"Layout.bsx",
				r#"<html lang="en"><RouteHead/><body><main><slot/></main></body></html>"#,
			),
		] {
			fs_ext::write(dir.path().join(path), content).unwrap();
		}
		fs_ext::write(dir.path().join("fonts/inter.ttf"), FontFace::TEST_FONT)
			.unwrap();
		dir
	}

	/// The png `args` render, accepting `image/png`.
	#[cfg(feature = "vector")]
	async fn png(dir: &TempDir, args: &str) -> Raster {
		let response =
			run(&format!("render {} {args}", dir.path()), MediaType::Png).await;
		let bytes =
			response.into_result().await.unwrap().bytes().await.unwrap();
		Raster::from_png(&bytes).unwrap()
	}

	/// A document drawn as one png frame, its circle filled and its corners
	/// transparent.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn draws_a_document_as_a_png() {
		let dir = picture_package();
		let frame = png(&dir, "--document=logo.bsx --width=200").await;
		(frame.width(), frame.height()).xpect_eq((200, 200));
		frame.pixel(100, 100).xpect_eq([0x00, 0x6C, 0x4F, 255]);
		frame.pixel(2, 2)[3].xpect_eq(0);
	}

	/// Several `--time` draw a sheet, a frame each.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn draws_a_sheet_of_a_document() {
		let dir = picture_package();
		let sheet =
			png(&dir, "--document=logo.bsx --time=0s --time=1s --width=100")
				.await;
		let gap = TimelineFrameSheet::GAP;
		sheet.width().xpect_eq(gap + 2 * (100 + gap));
	}

	/// A document's actions are baked, so each `--time` is of the timeline
	/// they make and an `--interval` runs through it.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn draws_a_document_at_a_time_of_its_actions() {
		let dir = picture_package();
		let center = async |time: &str| {
			png(
				&dir,
				&format!("--document=grow.bsx --time={time} --width=100"),
			)
			.await
			.pixel(50, 50)
		};
		center("0s").await.xpect_eq([0, 0, 0, 255]);
		let midway = center("500ms").await;
		(midway[0] > 0 && midway[0] < 255).xpect_true();
		center("1s").await.xpect_eq([255, 255, 255, 255]);
		center("2s").await.xpect_eq([255, 255, 255, 255]);
		let gap = TimelineFrameSheet::GAP;
		png(&dir, "--document=grow.bsx --interval=500ms --width=100")
			.await
			.width()
			// 0s, 500ms and 1s
			.xpect_eq(gap + 3 * (100 + gap));
	}

	/// A page's picture is drawn as its document's is.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn draws_a_page_as_a_png() {
		let dir = picture_package();
		png(&dir, "--route=logo --time=1.2s --width=200")
			.await
			.xpect_eq(png(&dir, "--document=logo.bsx --width=200").await);
	}

	/// A page's actions are baked as a document's are, so each `--time` is of
	/// the timeline they make.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn draws_a_page_at_a_time_of_its_actions() {
		let dir = picture_package();
		let center = async |time: &str| {
			png(&dir, &format!("--route=grow --time={time} --width=100"))
				.await
				.pixel(50, 50)
		};
		center("0s").await.xpect_eq([0, 0, 0, 255]);
		center("1s").await.xpect_eq([255, 255, 255, 255]);
	}

	/// The svg `args` render, accepting `image/svg+xml`.
	#[cfg(feature = "vector")]
	async fn svg(dir: &TempDir, args: &str) -> String {
		run(&format!("render {} {args}", dir.path()), MediaType::Svg)
			.await
			.into_result()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
	}

	/// A document's and a page's actions are baked, so its svg animates the
	/// timeline they make, in the form `--svg-animation` names.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn writes_an_animated_svg() {
		let dir = picture_package();
		let fill = r##"<animate attributeName="fill" values="#000000;#FFFFFF" begin="0" dur="1" fill="freeze"/>"##;
		svg(&dir, "--document=grow.bsx").await.xpect_contains(fill);
		svg(&dir, "--route=grow").await.xpect_contains(fill);
		svg(&dir, "--document=grow.bsx --svg-animation=css")
			.await
			.xpect_contains("@keyframes");
	}

	/// A document or page with no picture is refused as unacceptable.
	#[cfg(feature = "vector")]
	#[beet::test]
	async fn refuses_what_holds_no_picture() {
		let dir = picture_package();
		for args in ["--document=main.bsx", "--route=about"] {
			let response =
				run(&format!("render {} {args}", dir.path()), MediaType::Png)
					.await;
			response.status().xpect_eq(StatusCode::NOT_ACCEPTABLE);
			response.text().await.unwrap().xpect_contains("no `<svg>`");
		}
	}
}
