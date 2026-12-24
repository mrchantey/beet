use crate::prelude::*;
use beet::prelude::*;

/// Exports a document of a package as an mp4: built beneath the package's
/// root, reading what applies at its router as `beet render --document`
/// does, its actions baked into its timeline, and each frame drawn from the
/// sampler and the raster, piped to `ffmpeg` and muxed with the timeline's
/// sound and its cues as a subtitle track ([`VideoExport`]). It runs where
/// `ffmpeg` is installed and is refused elsewhere naming what is missing.
///
/// `--width` and `--height` (1920 by 1080) are even, the picture fit within
/// and centered on its scheme's background, `--fps` the frames a second
/// (60), `--color-scheme` the scheme its tones are resolved in, and
/// `--output` the file written, `<document stem>.mp4` in the working
/// directory unless set.
///
/// ```sh
/// beet export-video site --document=splash.bsx --width=1280 --height=720 --fps=30
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ExportVideo(
	/// The package: its entry document, or the folder holding one.
	#[param(path, rest)]
	package: SmolPath,
	/// The document exported, ie `--document=splash.bsx`.
	#[param]
	document: String,
	/// The width in pixels, even (default `1920`).
	#[param]
	width: Option<u32>,
	/// The height in pixels, even (default `1080`).
	#[param]
	height: Option<u32>,
	/// Frames a second (default `60`).
	#[param]
	fps: Option<u32>,
	/// The file written, default `<document stem>.mp4` in the working
	/// directory.
	#[param]
	output: Option<SmolPath>,
	// declared so `--help` lists `--color-scheme`, read from the request
	_scheme: Params<ColorSchemeParams>,
	package_params: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let root = package_params.load(&cx.caller, &package).await?;
	let router = cx
		.world()
		.with(move |world: &mut World| {
			world.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
		})
		.await
		.ok()
		.and_then(Result::ok)
		.unwrap_or(root);
	let document = DocPath::parse(&document)?;
	let output = match output {
		Some(output) => AbsPath::new(output)?,
		None => AbsPath::new(format!("{}.mp4", document.file_stem()?))?,
	};
	let mut export = VideoExport::default()
		.with_width(width.unwrap_or(VideoExport::WIDTH))
		.with_height(height.unwrap_or(VideoExport::HEIGHT))
		.with_fps(fps.unwrap_or(VideoExport::FPS));
	if let Some(scheme) = ColorSchemeParams::of(&cx.input) {
		export = export.with_scheme(scheme);
	}
	let world = cx.world();
	let mp4 = DocumentRender::new(document)
		.with_parent(root)
		.with_scope(router)
		.build_then(&world, async |built| {
			export.export(&world, built.site).await
		})
		.await?;
	fs_ext::write_async(&output, mp4.bytes()).await?;
	Response::ok_text(format!("exported {output}\n")).xok()
}

#[cfg(test)]
mod test {
	use super::*;

	/// A package holding `bloom.bsx`, a dot growing over 300ms, in a
	/// temporary directory.
	fn bloom_package() -> TempDir {
		let dir = TempDir::new().unwrap();
		for (path, content) in [
			("main.bsx", r#"<Router/>"#),
			(
				"bloom.bsx",
				r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.2 bx:ref="dot" {Fill{paint: "#006C4F"}}/>
</ShapeView>
<Tween field="CircleShape.radius" to=0.8 duration="300ms"
	ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:dot))}/>"##,
			),
		] {
			fs_ext::write(dir.path().join(path), content).unwrap();
		}
		dir
	}

	/// `args` run through a host carrying only the [`ExportVideo`] route.
	async fn run(args: &str) -> Response {
		let mut world = crate::commands::render_world();
		let host = world
			.spawn((Router, children![route::new("export-video", ExportVideo)]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				args,
			)))
			.await
			.unwrap()
	}

	/// The document is written as an mp4 where `--output` names, at the
	/// size asked.
	#[beet::test(timeout_ms = 120_000)]
	#[ignore = "needs ffmpeg: just test-video"]
	async fn exports_a_document() {
		let dir = bloom_package();
		let output = dir.path().join("out/bloom.mp4");
		run(&format!(
			"export-video {} --document=bloom.bsx --width=64 --height=48 \
			 --fps=10 --output={output}",
			dir.path()
		))
		.await
		.into_result()
		.await
		.unwrap()
		.text()
		.await
		.unwrap()
		.xpect_contains("exported");
		let mp4 = fs_ext::read(&output).unwrap();
		// an mp4's first box names its brand
		(&mp4[4..8] == b"ftyp").xpect_true();
	}

	/// An odd size is refused before anything is drawn.
	#[beet::test(timeout_ms = 120_000)]
	async fn refuses_an_odd_size() {
		let dir = bloom_package();
		let response = run(&format!(
			"export-video {} --document=bloom.bsx --width=65",
			dir.path()
		))
		.await;
		response.status().is_ok().xpect_false();
		response.text().await.unwrap().xpect_contains("even");
	}
}
