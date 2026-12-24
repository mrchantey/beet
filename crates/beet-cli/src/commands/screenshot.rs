use beet::exports::bytes::Bytes;
use beet::prelude::webdriver::*;
use beet::prelude::*;
use core::time::Duration;

/// Captures a png of a url via a headless browser (webdriver): the viewport
/// by default, `--full-page` for the whole document, or `--selector` for one
/// element. Color schemes and other page state ride the url itself, eg
/// `?color-scheme=dark`.
///
/// ```sh
/// beet screenshot http://localhost:8337/docs --output=docs.png
/// beet screenshot 'http://localhost:8337/docs/design/counter?color-scheme=dark' \
///   --selector='#sidebar' --output=sidebar.png
/// beet screenshot http://localhost:8001/-/dashboards/youtube --full-page \
///   --wait-selector='#chart-own-uploads table' --wait-duration=30s \
///   --output=youtube.png
/// ```
#[action(route = "screenshot/*url")]
#[derive(Component, Reflect)]
#[reflect(Component)]
// `CaptureScreenshot` not `Screenshot`: bevy's render stack registers its own
// `Screenshot` component under the render features, and two short type paths
// cannot share a tag
pub async fn CaptureScreenshot(
	/// Viewport width in px (default 1280).
	#[param]
	width: Option<u32>,
	/// Viewport height in px (default 800).
	#[param]
	height: Option<u32>,
	/// Capture the full document instead of the viewport.
	#[param]
	full_page: bool,
	/// Clip to the first element matching this css selector (auto-waits for
	/// it to appear).
	#[param]
	selector: Option<String>,
	/// Wait for this css selector before capturing, for a page whose content
	/// arrives after load, ie a chart that fetches its own data.
	#[param]
	wait_selector: Option<String>,
	/// How long `--wait-selector` and `--selector` may wait for content that
	/// takes longer than a page load to arrive, unit-suffixed, ie `30s`
	/// (default 4s).
	#[param]
	wait_duration: Option<Duration>,
	/// Output path (default `screenshot.png`).
	#[param]
	output: Option<SmolPath>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	// like `run-wasm`, the greedy capture keeps the url as intact trailing
	// segments; rejoin and drop the command segment
	let segments = cx.input.path();
	if segments.len() < 2 {
		return Err(HttpError::bad_request(
			"usage: beet screenshot <url> [--output=path.png]",
		)
		.into());
	}
	let url = segments[1..].join("/");

	let width = width.unwrap_or(1280);
	let height = height.unwrap_or(800);
	let output = output.unwrap_or_else(|| SmolPath::new("screenshot.png"));

	// owned args + a helper fn: inline borrows across the awaits here trip
	// the action macro's `Send` bound ("implementation of `Send` is not
	// general enough"), the same shape `export_pdf` uses
	let png = capture(
		url,
		width,
		height,
		full_page,
		selector.clone(),
		wait_selector.clone(),
		wait_duration,
	)
	.await?;
	fs_ext::write(&output, &png)?;
	Response::ok_text(format!("wrote {output} ({} bytes)\n", png.len())).xok()
}

/// Drive one headless browser session and capture the requested png.
async fn capture(
	url: String,
	width: u32,
	height: u32,
	full_page: bool,
	selector: Option<String>,
	wait_selector: Option<String>,
	wait_duration: Option<Duration>,
) -> Result<Bytes> {
	let browser = DrivenPage::visit(&url).await?;
	let page = match wait_duration {
		Some(duration) => browser.page().clone().with_timeout(duration),
		None => browser.page().clone(),
	};
	page.set_viewport(width, height).await?;
	// the viewport is set before the wait, so a page that lays out from its
	// own size has the final one while it fills
	if let Some(wait_selector) = wait_selector {
		page.try_find(&wait_selector).await?;
	}
	let png = match selector {
		Some(selector) => {
			let element = page.try_find(&selector).await?;
			element.screenshot().await?
		}
		None if full_page => {
			let options = ScreenshotOptions::full_page();
			page.screenshot_with_options(&options).await?
		}
		None => page.screenshot().await?,
	};
	browser.kill().await?;
	Ok(png)
}
