//! The `still` and `storyboard` verbs: a document's picture drawn to a png
//! at an instant of its timeline, or a sheet of them.
use crate::prelude::*;
use beet::prelude::*;

/// Draws a document's picture, its outermost `<svg>`, to a png at an
/// instant of its timeline ([`StillRenderer`]), as a document with no
/// timeline is drawn as it is.
///
/// The package loads as `check` loads it, held [`Inert`] so no action runs,
/// and the document is instantiated beneath its root reading what applies
/// at its router, so it wears the theme a site declares there. Text is set in the `--font` files of the package alone,
/// so a still is the same on every machine.
///
/// ```sh
/// beet still examples/beetmania --document=logo.bsx --width=1080 --color-scheme=dark
/// ```
#[action(route = "still/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ExportStill(
	/// The instant drawn, unit suffixed, ie `--at=1.2s` (default `0s`).
	#[param]
	at: Option<Duration>,
	/// The width in pixels (default 1280).
	#[param]
	width: Option<u32>,
	/// The height in pixels, the picture fitted and centered within it,
	/// else as tall as its view makes it.
	#[param]
	height: Option<u32>,
	/// The png written (default `still.png`), in the working directory.
	#[param]
	output: Option<SmolPath>,
	picture: Params<PictureParams>,
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let frame = match (width.unwrap_or(StillRenderer::WIDTH), height) {
		(width, Some(height)) => RasterFrame::Fit(UVec2::new(width, height)),
		(width, None) => RasterFrame::Width(width),
	};
	let picture = picture.load(&package_params, &cx, frame).await?;
	let at = at.unwrap_or_default();
	let still = cx
		.world()
		.with(move |world: &mut World| picture.stills.still(world, at))
		.await?;
	PictureParams::write(still, output, "still.png").await
}

/// Draws one sheet of a document's picture at chosen times, each still
/// labeled with its time ([`Storyboard`]): every `--at`, else every
/// `--every` from the start to the end of its timeline, else wherever an
/// edit starts or ends. A document with no timeline is one still, as it is.
///
/// ```sh
/// beet storyboard examples/beetmania --document=logo.bsx --at=0s --at=0.6s --columns=2
/// ```
#[action(route = "storyboard/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ExportStoryboard(
	/// An instant drawn, unit suffixed, ie `--at=1.2s`. Repeatable.
	#[param]
	at: Vec<Duration>,
	/// Draw an instant this often from the start to the end of the
	/// timeline, unit suffixed, ie `--every=250ms`.
	#[param]
	every: Option<Duration>,
	/// How many stills a row holds (default 4).
	#[param]
	columns: Option<u32>,
	/// The width of one still in pixels (default 480).
	#[param]
	width: Option<u32>,
	/// The png written (default `storyboard.png`), in the working directory.
	#[param]
	output: Option<SmolPath>,
	picture: Params<PictureParams>,
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let frame = RasterFrame::Width(width.unwrap_or(Storyboard::WIDTH));
	let picture = picture.load(&package_params, &cx, frame).await?;
	let times = match (at.is_empty(), every) {
		(false, _) => at,
		(true, Some(every)) if every.is_zero() => {
			bevybail!("`--every` is a span of time above zero, ie `250ms`")
		}
		(true, Some(every)) => picture.every(every),
		(true, None) => picture.boundaries(),
	};
	let storyboard = Storyboard::new(times)
		.with_columns(columns.unwrap_or(Storyboard::COLUMNS));
	let sheet = cx
		.world()
		.with(move |world: &mut World| {
			storyboard.render(world, &picture.stills)
		})
		.await?;
	PictureParams::write(sheet, output, "storyboard.png").await
}

/// What the `still` and `storyboard` verbs both take: the document whose
/// picture is drawn, the fonts it is set in and the scheme it wears.
#[derive(Reflect)]
pub(crate) struct PictureParams {
	/// The document whose picture is drawn, a path in the package, ie
	/// `--document=logo.bsx`.
	document: String,
	/// A TTF or OTF of the package text is set in, ie
	/// `--font=assets/fonts/InterVariable.ttf`. Repeatable, the first the
	/// face unstyled text takes.
	font: Vec<String>,
	/// The color scheme the picture is drawn in, else its own.
	color_scheme: Option<ColorScheme>,
}

/// A document's picture loaded for drawing.
struct LoadedPicture {
	/// Its stills, set in the package's fonts.
	stills: StillRenderer,
	/// Its timeline, none until a document's run is baked.
	timeline: Option<Timeline>,
}

impl PictureParams {
	/// How long a document has to load.
	const LOAD_DEADLINE: Duration = Duration::from_secs(30);

	/// The package loaded inert, the document instantiated beneath its
	/// root and its picture ready to draw as `frame` asks.
	async fn load(
		&self,
		package_params: &PackageParams,
		cx: &ActionContext<RequestParts>,
		frame: RasterFrame,
	) -> Result<LoadedPicture> {
		let package_path = package_arg(&cx.input)?;
		let root = package_params.load(&cx.caller, &package_path).await?;
		let document = DocPath::parse(&self.document)?;
		let world = cx.world();

		// the package's fonts, read from its store
		let store = world
			.with(move |world: &mut World| {
				world.with_state::<AncestorQuery<&BlobStore>, _>(|stores| {
					stores.get(root).cloned()
				})
			})
			.await
			.map_err(|_| {
				bevyhow!("the package holds no store to read fonts from")
			})?;
		let mut rasterizer = SvgRasterizer::default();
		for font in &self.font {
			let bytes = store.get(&FwdPath::new(font)?).await?.to_vec();
			rasterizer = rasterizer.with_font(bytes)?;
		}

		// the document's scene, built beneath the inert root and reading
		// what applies at its router, so it wears a theme declared there
		let site = world
			.with(move |world: &mut World| {
				let scope = world
					.run_system_cached_with(find_router, root)
					.ok()
					.and_then(Result::ok)
					.unwrap_or(root);
				world
					.spawn((
						ChildOf(root),
						ScopeAnchor(scope),
						Instance::new(document),
					))
					.id()
			})
			.await;
		TemplatePending::settle_before(&world, Self::LOAD_DEADLINE).await?;
		let label = self.document.clone();
		let scheme = self.color_scheme;
		world
			.with(move |world: &mut World| -> Result<LoadedPicture> {
				if world.get::<Activation>(site).is_none() {
					bevybail!("`{label}` did not load, see the log for why");
				}
				let view =
					Self::outermost_svg(world, site).ok_or_else(|| {
						bevyhow!(
							"`{label}` draws no `<svg>`, so it has no still"
						)
					})?;
				let mut stills = StillRenderer::new(view)
					.with_rasterizer(rasterizer)
					.with_frame(frame);
				if let Some(scheme) = scheme {
					stills = stills.with_scheme(scheme);
				}
				LoadedPicture {
					stills,
					timeline: None,
				}
				.xok()
			})
			.await
	}

	/// The first `<svg>` beneath `site` with none above it, in tree order.
	fn outermost_svg(world: &mut World, site: Entity) -> Option<Entity> {
		world.with_state::<(Query<&Children>, ElementQuery), _>(
			|(children, elements)| {
				let is_svg = |entity: Entity| {
					elements
						.get(entity)
						.is_ok_and(|element| element.tag() == "svg")
				};
				// a breadth first walk finds an outer svg before any in it
				let mut queue = std::collections::VecDeque::from([site]);
				while let Some(entity) = queue.pop_front() {
					if is_svg(entity) {
						return Some(entity);
					}
					queue.extend(children.get(entity).into_iter().flatten());
				}
				None
			},
		)
	}

	/// `raster` written as a png to `output`, else `default`.
	async fn write(
		raster: Raster,
		output: Option<SmolPath>,
		default: &str,
	) -> Result<Response> {
		let output = AbsPath::new(output.unwrap_or_else(|| default.into()))?;
		fs_ext::write_async(&output, raster.to_png()?).await?;
		Response::ok_text(format!(
			"wrote a {}x{} png to {output}\n",
			raster.width(),
			raster.height()
		))
		.xok()
	}
}

impl LoadedPicture {
	/// Every instant `every` apart from the start to the end of the
	/// timeline, the start alone with none.
	fn every(&self, every: Duration) -> Vec<Duration> {
		let end = self
			.timeline
			.as_ref()
			.map(Timeline::duration)
			.unwrap_or_default();
		core::iter::successors(Some(Duration::ZERO), |time| {
			Some(*time + every).filter(|next| *next <= end)
		})
		.collect()
	}

	/// Wherever an edit of the timeline starts or ends, the start alone
	/// with none.
	fn boundaries(&self) -> Vec<Duration> {
		self.timeline
			.as_ref()
			.map(Timeline::boundaries)
			.unwrap_or_else(|| vec![Duration::ZERO])
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// `args` run through a host carrying only the picture verbs, in a
	/// fresh world drawing shapes.
	async fn run(args: &str) -> Response {
		let mut world =
			(AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
				.into_world();
		let host = world
			.spawn((Router, children![ExportStill, ExportStoryboard]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				args,
			)))
			.await
			.unwrap()
	}

	/// A beetmania package drawing one picture, `logo.bsx`, in a temporary
	/// directory.
	fn package() -> TempDir {
		let dir = TempDir::new().unwrap();
		fs_ext::write(dir.path().join("main.bsx"), "<div/>").unwrap();
		fs_ext::write(
			dir.path().join("logo.bsx"),
			r##"<ShapeView size={[2, 2]}><CircleShape radius=0.8 {Fill{paint: "#006C4F"}}/></ShapeView>"##,
		)
		.unwrap();
		dir
	}

	/// The png `response` says it wrote.
	async fn written(response: Response) -> Raster {
		let text = response.unwrap_str().await;
		let path = text.trim().rsplit(" to ").next().unwrap().to_string();
		Raster::from_png(&fs_ext::read(path).unwrap()).unwrap()
	}

	#[beet::test]
	async fn draws_a_document_as_a_still() {
		let dir = package();
		let output = dir.path().join("logo.png");
		let still = written(
			run(&format!(
				"still {} --document=logo.bsx --width=200 --output={output}",
				dir.path()
			))
			.await,
		)
		.await;
		(still.width(), still.height()).xpect_eq((200, 200));
		still.pixel(100, 100).xpect_eq([0x00, 0x6C, 0x4F, 255]);
		still.pixel(2, 2)[3].xpect_eq(0);
	}

	/// A document with no timeline is one still, drawn as it is.
	#[beet::test]
	async fn draws_a_storyboard_of_one_still() {
		let dir = package();
		let output = dir.path().join("board.png");
		let sheet = written(
			run(&format!(
				"storyboard {} --document=logo.bsx --width=100 --output={output}",
				dir.path()
			))
			.await,
		)
		.await;
		sheet.width().xpect_eq(Storyboard::GAP * 2 + 100);
	}

	#[beet::test]
	async fn refuses_a_document_with_no_picture() {
		let dir = package();
		run(&format!("still {} --document=main.bsx", dir.path()))
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("draws no `<svg>`");
	}
}
