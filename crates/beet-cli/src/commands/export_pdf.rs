#[cfg(feature = "pdf")]
use super::pdf_ext;
use crate::prelude::*;
use beet::prelude::webdriver::*;
use beet::prelude::*;

/// Exports the public pages of a package to PDF via a headless browser
/// (webdriver), merged into one document in route order or, with
/// `--separate`, one file per route.
///
/// Builds and validates the package, boots its declared `HttpServer` on an
/// ephemeral port, then prints each public page
/// ([`ActionNode::is_public_page`], the sitemap's rule). `--width`/`--height` set the page size (in
/// `--unit`s: `mm` default, or `px`), `--zoom` scales the content, `--page-ranges`
/// limits each route's pages (ie `--page-ranges=1` for a single page),
/// `--include`/`--exclude` glob-filter the routes, and `--search-params` rides every
/// request (eg to drive `color-scheme`). Merging needs the `pdf` feature; `--separate`
/// does not.
///
/// ```sh
/// beet export-pdf site --width=1920 --height=1080 --unit=px --zoom=1.5 \
///   --search-params="color-scheme=light"
/// ```
#[action(route = "export-pdf/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ExportPdf(
	/// Page width in `--unit`s (default A4 width).
	#[param]
	width: Option<f64>,
	/// Page height in `--unit`s (default A4 height).
	#[param]
	height: Option<f64>,
	/// Unit for `--width`/`--height`: `mm` (default) or `px` (96 dpi).
	#[param]
	unit: Option<String>,
	/// Zoom factor for the content, `0.1` to `2.0` (default `1.0`). Raise it when
	/// a large `--width`/`--height` renders the text too small.
	#[param]
	zoom: Option<f64>,
	/// Limit each route's printed pages, ie `--page-ranges=1` for a single page,
	/// or `--page-ranges=1-3,5`.
	#[param]
	page_ranges: Option<String>,
	/// Glob of route paths to include, ie `--include="blog/**"`.
	#[param]
	include: Option<String>,
	/// Glob of route paths to exclude, ie `--exclude="draft/**"`.
	#[param]
	exclude: Option<String>,
	/// Query string appended to every page request, ie
	/// `--search-params="color-scheme=dark"`.
	#[param]
	search_params: Option<String>,
	/// Write one PDF per route to `<output>/<route>.pdf` instead of merging them
	/// into a single document.
	#[param]
	separate: bool,
	/// Output path: the merged file (default `<package>.pdf`), or with
	/// `--separate` the directory for per-route files (default
	/// `<package>-pdf`), in the working directory.
	#[param]
	output: Option<SmolPath>,
	/// Disable page margins.
	#[param]
	no_margin: bool,
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let package_path = package_arg(&cx.input)?;
	let root = package_params.load(&cx.caller, &package_path).await?;

	// validate before exporting, like `check`: a broken package fails with a
	// non-zero exit rather than shipping a broken PDF.
	let report = CheckReport::check_routes(&cx.world(), root).await?;
	report.log();
	if report.has_errors() {
		return Response::status_text(
			StatusCode::INTERNAL_SERVER_ERROR,
			format!(
				"export aborted: {} render error(s), see log\n",
				report.error_count()
			),
		)
		.xok();
	}

	// resolve the page size (cm, the `PdfPageSize` unit) and matching browser
	// viewport (px), defaulting to A4 when a dimension is unset.
	let unit = PdfUnit::parse(unit.as_deref())?;
	let (page_size, viewport) = resolve_size(width, height, unit);
	let mut options = PdfOptions {
		page_size,
		..default()
	};
	if no_margin {
		options.margin = PdfMargin::none();
	}
	// `--page-ranges` limits each route's printed pages, eg `1` for a single page.
	if let Some(ranges) = &page_ranges {
		options.page_ranges = ranges
			.split(',')
			.map(|range| range.trim().to_string())
			.collect();
	}
	// `--zoom` scales the content, eg to enlarge text on a large page.
	if let Some(zoom) = zoom {
		if !(0.1..=2.0).contains(&zoom) {
			bevybail!("--zoom must be between 0.1 and 2.0");
		}
		options.scale = zoom;
	}

	// the package's public pages, glob-filtered by `--include`/`--exclude`.
	let mut filter = GlobFilter::default();
	if let Some(include) = &include {
		filter = filter.with_include(include);
	}
	if let Some(exclude) = &exclude {
		filter = filter.with_exclude(exclude);
	}
	let is_prod = BootstrapConfig::get().is_prod();
	let paths = cx
		.world()
		.with(move |world: &mut World| public_pages(world, root, is_prod))
		.await?
		.into_iter()
		.filter(|path| filter.passes(path.as_str()))
		.collect::<Vec<_>>();
	if paths.is_empty() {
		bevybail!("no pages matched, nothing to export");
	}

	// what the entry's own load would have called for the site: the nearest
	// `CallOnReady` at or above the router serving it, else the root.
	let host = cx
		.world()
		.with(move |world: &mut World| -> Result<Entity> {
			let router = world
				.run_system_cached_with::<_, Result<Entity>, _, _>(
					find_router,
					root,
				)??;
			world
				.with_state::<AncestorQuery<&CallOnReady>, _>(|armed| {
					armed.get_entity(router)
				})
				.unwrap_or(root)
				.xok()
		})
		.await?;

	// boot the entry's declared http server on an ephemeral port so the headless
	// browser fetches real, asset-resolved pages. the boot parks on the server's
	// `Running` keep-alive, so launch it fire-and-forget (driven by the runtime loop)
	// and wait for the bound port.
	cx.world()
		.run_async_local(move |world| async move {
			CallOnReady::call(
				world.entity(host),
				Request::from_cli_str("--server=http --port=0"),
			)
			.await?;
			Ok(())
		})
		.await;
	let port = super::wait_for_port().await?;

	// the query rides every request verbatim, eg `?color-scheme=dark`.
	let query = search_params
		.as_deref()
		.filter(|search| !search.is_empty())
		.map(|search| format!("?{search}"))
		.unwrap_or_default();
	let base = format!("http://127.0.0.1:{port}");
	let pages = export_pages(&paths, &base, &query, viewport, &options).await?;

	// stop the servers: removing a parked `Running` fires its teardown observer,
	// which drops the listener. Servers are child entities under the root.
	cx.world()
		.with(move |world: &mut World| {
			world
				.entity_mut(root)
				.remove_recursive::<Children, Running<Response>>();
		})
		.await;

	// `--separate` writes one file per route to a dir; the default merges into one
	// file (which needs the `pdf` feature), named for the package.
	let output = match output {
		Some(output) => AbsPath::new(output)?,
		None => {
			let name = package_name(&package_path)?;
			AbsPath::new(match separate {
				true => format!("{name}-pdf"),
				false => format!("{name}.pdf"),
			})?
		}
	};
	let count = if separate {
		write_separate(pages, &output).await?
	} else {
		write_concat(pages, &output).await?
	};
	Response::ok_text(format!("exported {count} pages to {output}\n")).xok()
}

/// The paths of the public pages under `root`, in route-tree order: the
/// pages a sitemap lists and dispatch serves in a process of this stage
/// ([`ActionNode::is_public_page`]).
fn public_pages(
	world: &World,
	root: Entity,
	is_prod: bool,
) -> Result<Vec<FwdPath>> {
	RouteTree::of(world, root)?
		.flatten_nodes()
		.into_iter()
		.filter(|node| {
			node.is_public_page(
				world.entity(node.entity).get::<RouteMeta>(),
				is_prod,
			)
		})
		.map(|node| node.path.annotated_path().clone())
		.collect::<Vec<_>>()
		.xok()
}

/// Drives one headless browser session over `paths`, returning each route paired
/// with its printed PDF. Reusing the session (navigating between routes) avoids a
/// browser process per page.
async fn export_pages(
	paths: &[FwdPath],
	base: &str,
	query: &str,
	viewport: (u32, u32),
	options: &PdfOptions,
) -> Result<Vec<(FwdPath, Vec<u8>)>> {
	let mut page = Browser::new().await?;
	page.set_viewport(viewport.0, viewport.1).await?;

	let mut pdfs = Vec::with_capacity(paths.len());
	for path in paths {
		let url = format!("{base}{}{query}", path.with_leading_slash());
		page.navigate(&url).await?;
		pdfs.push((path.clone(), page.export_pdf_with_options(options).await?));
	}
	page.kill().await?;
	Ok(pdfs)
}

/// Writes one PDF per route under `dir` as `<route>.pdf` (the home route as
/// `index.pdf`), returning the count.
async fn write_separate(
	pages: Vec<(FwdPath, Vec<u8>)>,
	dir: &AbsPath,
) -> Result<usize> {
	let count = pages.len();
	for (path, bytes) in pages {
		let name = match path.as_str() {
			"" => "index",
			path => path,
		};
		fs_ext::write_async(&dir.join(format!("{name}.pdf")), bytes).await?;
	}
	Ok(count)
}

/// Merges the per-route PDFs into one document at `output`, in route order.
#[cfg(feature = "pdf")]
async fn write_concat(
	pages: Vec<(FwdPath, Vec<u8>)>,
	output: &AbsPath,
) -> Result<usize> {
	let count = pages.len();
	let merged =
		pdf_ext::merge(pages.into_iter().map(|(_, bytes)| bytes).collect())?;
	fs_ext::write_async(output, merged).await?;
	Ok(count)
}

/// Without the `pdf` feature there is no merge backend, so concatenation errors
/// with guidance toward `--separate` or a `pdf`-enabled build.
#[cfg(not(feature = "pdf"))]
async fn write_concat(
	_pages: Vec<(FwdPath, Vec<u8>)>,
	_output: &AbsPath,
) -> Result<usize> {
	bevybail!(
		"merging into one PDF needs the `pdf` feature; rebuild with \
		 `--features pdf`, or pass `--separate` to write one file per route"
	)
}

/// Resolves the `(page_size_cm, viewport_px)` pair from the `--width`/`--height`
/// params, defaulting each unset dimension to A4.
fn resolve_size(
	width: Option<f64>,
	height: Option<f64>,
	unit: PdfUnit,
) -> (PdfPageSize, (u32, u32)) {
	let a4 = PdfPageSize::a4();
	let (width_cm, viewport_w) = match width {
		Some(width) => (unit.to_cm(width), unit.to_px(width)),
		None => (a4.width, PdfUnit::cm_to_px(a4.width)),
	};
	let (height_cm, viewport_h) = match height {
		Some(height) => (unit.to_cm(height), unit.to_px(height)),
		None => (a4.height, PdfUnit::cm_to_px(a4.height)),
	};
	(
		PdfPageSize::custom(width_cm, height_cm),
		(viewport_w as u32, viewport_h as u32),
	)
}

/// Unit for `--width`/`--height`: millimetres (default) or CSS pixels at 96 dpi.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum PdfUnit {
	#[default]
	Mm,
	Px,
}

impl PdfUnit {
	/// CSS pixels per inch, the standard `px` reference.
	const DPI: f64 = 96.0;

	/// Parse the `--unit` param, defaulting to `Mm` when unset.
	fn parse(value: Option<&str>) -> Result<Self> {
		match value.map(str::trim) {
			None | Some("") | Some("mm") => Ok(Self::Mm),
			Some("px") => Ok(Self::Px),
			Some(other) => {
				bevybail!("unknown --unit '{other}', expected 'mm' or 'px'")
			}
		}
	}

	/// Convert a value in this unit to centimetres (the [`PdfPageSize`] unit).
	fn to_cm(self, value: f64) -> f64 {
		match self {
			Self::Mm => value / 10.0,
			Self::Px => Self::px_to_cm(value),
		}
	}

	/// Convert a value in this unit to CSS pixels (the viewport unit).
	fn to_px(self, value: f64) -> f64 {
		match self {
			Self::Mm => value / 25.4 * Self::DPI,
			Self::Px => value,
		}
	}

	/// CSS pixels to centimetres at 96 dpi.
	fn px_to_cm(px: f64) -> f64 { px / Self::DPI * 2.54 }

	/// Centimetres to CSS pixels at 96 dpi.
	fn cm_to_px(cm: f64) -> f64 { cm / 2.54 * Self::DPI }
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn parses_unit() {
		PdfUnit::parse(None).unwrap().xpect_eq(PdfUnit::Mm);
		PdfUnit::parse(Some("px")).unwrap().xpect_eq(PdfUnit::Px);
		PdfUnit::parse(Some("bad")).xpect_err();
	}

	#[beet::test]
	fn px_size_round_trips_to_viewport() {
		// 1920x1080 px → the viewport is exactly that, and the cm page size
		// converts back to the same px (the print width matches the measured width).
		let (page_size, viewport) =
			resolve_size(Some(1920.0), Some(1080.0), PdfUnit::Px);
		viewport.xpect_eq((1920, 1080));
		PdfUnit::cm_to_px(page_size.width).xpect_close(1920.0);
		PdfUnit::cm_to_px(page_size.height).xpect_close(1080.0);
	}

	#[beet::test]
	fn unset_size_defaults_to_a4() {
		let (page_size, _) = resolve_size(None, None, PdfUnit::Mm);
		page_size.width.xpect_close(21.0);
		page_size.height.xpect_close(29.7);
	}
}
