# Verify the live site

Run the same checks on each target. For local, use the ports from `serve` and `BEET_STAGE=dev`. For dev, use `https://dev.beet.org`, `app.dev.beet.org:22`, and `BEET_STAGE=dev`. For prod, use `https://beet.org`, `app.beet.org:22`, and `BEET_STAGE=prod`. Take the analytics baseline in [check e](#e-cross-transport-analytics) **before** the browser, screenshot, and SSH visits. Check f is cloud-only; report an expected limitation separately from a pass.

## a. Raw HTTP

Use `curl` without following redirects when asserting a status or `Location`. Verify:

| Request | Expected result |
| --- | --- |
| `/` | `200`, landing page |
| `/docs`, `/docs/design`, `/docs/design/color_schemes` | `200`; `/docs` carries `noindex` |
| `/sitemap.xml` | `200`, no `/docs` URLs |
| `/docs/design/counter` | `200`, `Counter` and `You have clicked` |
| `/docs/design/counter?color-scheme=light` and `?color-scheme=dark` | `200` for both |
| `/blog` | `200`, a slug link per published post; count the links, since an empty index also returns `200` |
| `/blog/folk-technology` | `200` |
| `/blog/post-6` | `301` to `/blog/folk-technology`; sweep `/blog/post-1` through `/blog/post-15` and verify every `301` lands on a slug that returns `200` |
| `/deploy` | `404`, deploy verbs are not reachable on the served router |
| `/runtime/beet-full.wasm`, `/wasm/beet-full.wasm`, `/assets/wasm/beet-full.wasm` | `404`, old workspace build outputs must not ship |
| `/` and an unknown path with `Accept: application/json` | `200` with JSON for `/`, `404` for the miss, never `500` |

The counter carries an `application/vnd.beet.bootstrap` script and imports `/runtime/beet-site/browser/main.js?build=<cid>`. Fetch the referenced URL and confirm `200`. Other pages must not include a bootstrap script or `.wasm` URL. [`tests/site.rs`](../../../tests/site.rs) covers the in-process wiring. A legacy wasm path serving successfully suggests a stale or incorrectly borrowed file under `site/assets`; pulling assets does not prune that tree.

## b. Browser

With Chromium and `chromedriver` on `PATH`, run the committed test, setting `BEET_BASE_URL` to the target and `BEET_STAGE` to its stage:

```sh
BEET_STAGE=<stage> BEET_BASE_URL=<BASE_URL> cargo test --test site_browser \
  --features router,json,testing,webdriver -- --include-ignored
```

Use `cargo-queue` for the test when available. Confirm the case actually ran: it skips when `BEET_BASE_URL` is unset. On local, rebuild with `just build-wasm-site` before testing. [`tests/site_browser.rs`](../../../tests/site_browser.rs) is the source of truth for live counter clicks, link navigation, asset responses, stage-specific docs visibility, desktop layout, and mobile overflow. Do not ignore client errors or failed subresources; extend the test rather than adding an ad hoc duplicate.

## c. Screenshots

Capture `/`, `/docs/design/counter`, and `/docs/design/color_schemes` in default, light, and dark schemes. Save the PNGs in `.agents/tmp/` and inspect them, not just the command result. For example:

```sh
cargo run -p beet-cli --features infra,atproto -- screenshot \
  '<BASE_URL>/docs/design/counter?color-scheme=light' \
  --output=.agents/tmp/<step>-counter-light.png
```

Check typography, controls, and layout, and verify that light and dark differ. Default follows the OS scheme, so it can match light in headless Chromium. Third-party embeds may paint after capture. Also capture `/docs/design/table` at 1280 and 1920 pixels wide (`--width=1920` for the latter) and confirm tables fit the article and the sidebar matches the width on prose pages.

## d. SSH

Follow [SSH verification](ssh-verification.md) on the TUI port. Check the pinned fingerprint and run `ssh.sh` for navigation, concurrent sessions, counter state, no-PTY behavior, and images. The management port is not a substitute for this check.

## e. Cross-transport analytics

Query the summary before checks b–d and again afterwards. On local, query the table from the workspace entry while the server holds the site-entry lock. On dev and prod, wait until any running deploy exits before querying through the site entry.

```sh
cargo run -p beet-cli -- analytics summary --store=fs:target/stores/beet-site--dev--events
just beet-site --stage=<stage> --service-access=remote analytics summary
```

The event total must increase and prior events must remain visible. Confirm the summary contains page views for the paths visited, both `Web` and `Terminal` client kinds, and a country for web visits on dev/prod. A fresh cloud stage can already have events from internet probes, so check the delta rather than assuming a zero baseline. For missing countries, check that `assets/databases/country.mmdb` was pulled and borrowed into the published site. For zero events or 5xx responses, inspect the runtime logs for analytics writes and table names; search request status lines such as `-> 5[0-9][0-9]`, not a bare `500` that also matches durations.

The fast in-process check is `cargo test --test beet_site_analytics --features router,json,fs,testing`. It does not replace the live cross-transport check.

## f. Nightly rollup

The `beet-site--<stage>--rollup-daily` schedule invokes `beet-site--<stage>--rollup-function` at 03:00 UTC. Verify the schedule is enabled and targets that function with the `rollup` payload. The function is invoke-only; its logs are `/aws/lambda/beet-site--<stage>--rollup-function`.

[`site/main.bsx`](../../../site/main.bsx) currently declares a `DynamoTableBlock`, which cannot host the partition action. The resulting `TableError::Unsupported` naming `DurableObjectStore` is a known limitation, not a passing rollup. Record the operator's acceptance before deployment and confirm any failure you see matches that limitation. Skip this check locally, where there is no scheduled Lambda.

When verifying a deployment that supports rollup, look for `Post /rollup -> 200` in the latest log stream and confirm `analytics summary` spans the aggregate days. `--raw-only` reads only raw events. On dev, exercise a complete UTC day: with a fixture event dated yesterday, verify aggregate rows, then `analytics/events/<date>.db` in the archive bucket and the archived rows marked for expiration if testing with `keep_days=0`. Use the schedule's `ScheduledInvoke` payload for manual invocations. A repeat should report `0 days`. On prod, verify read-only by default. Never inject test events or run with `full` or `keep_days` overrides on prod.
