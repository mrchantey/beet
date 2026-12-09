//! The committed page-driving check for the browser render boot, the durable
//! form of the throwaway script that verified the wasm render work: serves the
//! built `beet-render.wasm` at a page generated through the real `<Wasm>`
//! template, boots it in headless chromium through the in-house webdriver, and
//! asserts both sides of the canvas design:
//!
//! - the WebGPU boot (chrome granted an adapter via `--enable-unsafe-webgpu
//!   --use-angle=gl`, a SwiftShader device in headless CI) claims a canvas,
//!   stamps `data-raw-handle` and draws real pixels into it;
//! - the GPU-less boot (default headless chrome, no adapter) still runs the
//!   whole render stack but stays surfaceless: no canvas is claimed.
//!
//! Ignored by default since it needs the wasm runtime and a browser on PATH:
//!
//! ```sh
//! just check-wasm-render   # builds the runtime, then runs this (needs chromedriver + a chromium)
//! ```

use super::browser_check::*;
use beet::prelude::webdriver::*;
use beet::prelude::*;

/// The entry the page boots: the smallest windowed wgpu scene, within the
/// served examples tree.
const SCENE_PACKAGE: &str = "/examples/spatial";
const SCENE_MAIN: &str = "scene_3d.bsx";

/// Read the claimed canvas back: `null` when no canvas is claimed, else
/// `[distinct_colors, width, height]`, resolved fully in-page so the test
/// never decodes a png.
const PIXEL_PROBE: &str = r#"(() => {
	const canvas = document.querySelector("canvas[data-raw-handle]");
	if (!canvas) return null;
	// only `toDataURL` snapshots a WebGPU canvas's presented frame in chrome
	// (`drawImage`/`createImageBitmap` read back blank), so round-trip through
	// an <img> to count pixels; `evaluate` awaits the promise.
	return new Promise((resolve) => {
		const img = new Image();
		img.onload = () => {
			const probe = document.createElement("canvas");
			probe.width = img.width;
			probe.height = img.height;
			const cx = probe.getContext("2d");
			cx.drawImage(img, 0, 0);
			const data = cx.getImageData(0, 0, probe.width, probe.height).data;
			const colors = new Set();
			for (let i = 0; i < data.length; i += 4) {
				colors.add((data[i] << 16) | (data[i + 1] << 8) | data[i + 2]);
			}
			resolve([colors.size, canvas.width, canvas.height]);
		};
		img.src = canvas.toDataURL();
	});
})()"#;

/// The check page, carrying the loader `<Wasm>` renders, so the loader
/// contract under test is the one the served `/render` page uses. No canvas
/// is supplied, exercising the created-and-appended path (`/render` covers
/// page-supplied).
fn render_page(linked: &LinkedPackage) -> Result<String> {
	let launch = BootstrapConfig {
		package: Some(StoreUri::http(&Url::coerce(SCENE_PACKAGE))?),
		entry: Some(SCENE_MAIN.into()),
		..default()
	};
	wasm_page(CheckRuntime::RENDER.loader(linked, launch)?)
}

#[beet::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-render` + chromedriver"]
async fn browser_render_boot() {
	CheckRuntime::RENDER.require();
	let linked = CheckRuntime::RENDER.linked().await.unwrap();
	let port = serve_wasm_page(render_page(&linked).unwrap(), linked)
		.await
		.unwrap();
	let url = format!("http://127.0.0.1:{port}/");

	// -- the WebGPU boot claims a canvas and draws --
	let mut browser = Browser::new_with_opts(
		Client::unique().unwrap(),
		NewSessionOptions::default()
			.with_disable_gpu(false)
			// `--use-angle=gl` is load-bearing: chrome's headless Vulkan path
			// (`--enable-features=Vulkan`, the item-35 flag set) instantly
			// destroys every created device on this chromium, plain JS pages
			// included; the gl-backed SwiftShader path renders fine
			.with_extra_args(vec![
				"--enable-unsafe-webgpu".into(),
				"--use-angle=gl".into(),
			]),
	)
	.await
	.unwrap();
	let console = browser.console().await.unwrap();
	browser.navigate(&url).await.unwrap();

	// the module fetch, adapter probe, runtime boot and first presented frame
	let mut log = String::new();
	let deadline = Instant::now() + Duration::from_secs(180);
	let (colors, width, height) = loop {
		drain(&console, &mut log);
		let probe = browser.evaluate_value(PIXEL_PROBE).await.unwrap();
		if let Ok(result) = probe.as_list() {
			// the canvas is claimed; break once pixels are nonuniform (the
			// first frames may still be clear-color only)
			let colors = result[0].as_i64().unwrap_or_default();
			if colors > 1 {
				break (
					colors,
					result[1].as_i64().unwrap_or_default(),
					result[2].as_i64().unwrap_or_default(),
				);
			}
		}
		if Instant::now() > deadline {
			panic!("no drawn canvas within deadline. console:\n{log}");
		}
		time_ext::sleep(Duration::from_millis(500)).await;
	};
	drain(&console, &mut log);
	log.xnot().xpect_contains("panicked");
	// the 3d scene draws many shades (sky, lit ground, shadow), so a low bar
	// still separates a real render from a cleared or garbage surface
	if colors <= 8 {
		panic!("only {colors} distinct colors in a {width}x{height} canvas");
	}
	(width > 0 && height > 0).xpect_true();
	browser.kill().await.unwrap();

	// -- the GPU-less boot runs but stays surfaceless --
	let mut browser =
		Browser::new_with_opts(Client::unique().unwrap(), default())
			.await
			.unwrap();
	let console = browser.console().await.unwrap();
	browser.navigate(&url).await.unwrap();
	// boot evidence: the render stack logs on the way up (GPU-less warnings at
	// minimum), so wait for the console to speak, settle, then assert
	let mut log = String::new();
	let deadline = Instant::now() + Duration::from_secs(60);
	while log.is_empty() {
		drain(&console, &mut log);
		if Instant::now() > deadline {
			panic!("gpu-less boot produced no console output");
		}
		time_ext::sleep(Duration::from_millis(500)).await;
	}
	time_ext::sleep(Duration::from_secs(5)).await;
	drain(&console, &mut log);
	log.xnot().xpect_contains("panicked");
	browser
		.evaluate_value(PIXEL_PROBE)
		.await
		.unwrap()
		// a claimed canvas here means the surfaceless constraint regressed
		.is_null()
		.xpect_true();
	browser.kill().await.unwrap();
}
