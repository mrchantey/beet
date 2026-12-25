# Verifying the web target

Two ways to a styled page: run the server (`cargo run -p beet-cli -- --entry=site serve --server=http`, :8337) and hit the live URL, or save a page to a file (`curl -s localhost:8337/<path> > page.html`; the stylesheet inlines, so `file://` needs no server). The live server is best for interactive checks; a file is best for a frozen snapshot. All browser driving goes through the in-house webdriver (`beet_net::webdriver`): `chromedriver` and a chromium/chrome on PATH are the only dependencies.

## Content first (cheap)

Most questions are content/structure, not pixels: is the text right, are elements present and ordered. Grep the rendered HTML (including the inlined `<style>` block) or take an accessibility-tree snapshot, both far cheaper than a screenshot. Reach for a screenshot only when the question is genuinely visual (spacing, colour, alignment, footer-at-bottom).

## Screenshot (one-shot)

```bash
beet screenshot http://localhost:8337/docs --output=out.png
beet screenshot 'file:///tmp/page.html' --width=1280 --height=820 --output=out.png   # footer-at-bottom
beet screenshot 'http://localhost:8337/docs?color-scheme=dark' --output=dark.png
beet screenshot http://localhost:8337/docs --selector='#sidebar' --output=sidebar.png  # clip to the element under test
beet screenshot http://localhost:8337/docs --full-page --output=full.png
```

Color schemes ride the url (`?color-scheme=light|dark`), applied server-side. `--selector` auto-waits for the element and crops to it, saving context when reading the png.

## Live reload

Serving with `--watch` (`beet --entry=site serve --server=http --watch`) makes every `SiteLayout` page reload itself on a save. Editing colours: a `<Theme>` in `main.bsx` or a `<Rule>` in `templates/Styles.bsx` is a structural edit (scene rebuild, ~2s on the site), a `Layout.bsx` or markdown edit re-fires in place (~150ms). `tests/live_reload_browser.rs` is the reference round trip: a `PageHarness::serve_app` over a fixture entry booted through the exact `--watch` path, edited on disk, asserted through `find_text` and `getComputedStyle` in a real browser. Fixtures must not live under `target/` (the `LiveReload` filter excludes it).

## A logged-in site (sessions, cookies, secrets)

A site behind a login is driven the same way, with three extra pieces. `NewSessionOptions::default().with_user_data_dir(dir)` runs the browser on a persistent profile (created owner-only), so a login survives between runs and the form is only filled when the site bounces to it. A password comes out of the entry's secrets document rather than an env var: seal it with `secrets/set NAME` (no `--role`, so it never enters the environment), read it in a verb with `OpenSecrets::find(world, "NAME")` and type it with `element.type_secret(&secret)`, which scrubs the value from any error; keep the driver log at its default `Warn`, since chromedriver echoes command params at `Info`. `page.cookies().await?.for_host(host)` lifts the session for a plain http client (`cookies.apply(Request::get(url))`), the hand-off that lets a bulk fetch run outside the browser. A single-page app that keeps fetching after `load` is waited out with `page.network().await?.drain_until_quiet(quiet_for, deadline)`, which also returns every request it saw.

## Probe + interact (functional)

Root causes and behavior checks without eyeballing: write a scratch `#[ignore = "smoketest"]` test (or extend an existing browser smoketest) driving `Page`/`WebElement` from `beet_net::prelude::webdriver`. `page.evaluate_value("getComputedStyle(...)")` dumps computed style or `getBoundingClientRect` as plain JSON; `page.click("summary")` (re-queries on staleness) then read back state with the auto-waiting matchers (`page.find("#caret").await.xpect_attr(..)`). The site smoketest at `tests/site_browser.rs` (`verifies_client`) is the reference for the full pattern: collectors for console/network, trusted clicks, `evaluate_value` for state. Capture the live reference and the local page and judge them side by side.
