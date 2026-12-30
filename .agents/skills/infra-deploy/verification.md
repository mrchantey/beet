# Verify the live site

Run the same checks on each target. The web half is the Worker's and the ssh half the box's, and both write one database.

| target | web base url | ssh | stage |
| --- | --- | --- | --- |
| local, native | `http://localhost:<http_port>` from `serve` | `127.0.0.1:<ssh_port>` | `dev` |
| local, Worker | `http://127.0.0.1:8787` under `wrangler dev` | the native runtime in the box's role | `local` |
| dev | `https://dev.beet.org` | `app.dev.beet.org:22` | `dev` |
| prod | `https://beet.org` | `app.beet.org:22` | `prod` |

Take the analytics baseline in [check e](#e-cross-transport-analytics) **before** the browser, screenshot and SSH visits. Prod is checked read-only: no fixture events, no rollup overrides, no conformance tables and no tampering, each check naming its prod form. Report an accepted limitation separately from a pass.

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
| `/_tables` and `/_cache/purge` unsigned, any method | `401`, kept to the package's runtimes |
| prod: `https://www.beet.org/blog?x=1` (dev declares no `www`) | `301` to `https://beet.org/blog?x=1`, the same path and query on the apex |
| dev and prod: `/` twice | the second answers `cf-cache-status: HIT` |
| dev and prod: `/docs` once its html answers `cf-cache-status: HIT`, with `Accept: text/markdown`, then `application/json` | markdown, then JSON, never the cached html, which says `Vary: Accept` |
| dev and prod: the thin runtime's file, the `beet-thin` address in the head of `/`, twice | the second answers `cf-cache-status: HIT`, `application/javascript` and the `Cache-Control` `<ServeRuntimes/>` declares |
| dev and prod: the script sandbox, the `sandbox` address in the table of `/`, twice | the second answers `cf-cache-status: HIT` and a `Content-Security-Policy` holding `default-src 'none'` and `sandbox allow-scripts` |

Every page carries an `application/vnd.beet.bootstrap` script and the loader that boots it where the thin runtime cannot serve it, and an `application/vnd.beet.page+json` script naming what it can. Only `/docs/design/color_schemes` and `/docs/design/logo` boot on load, each with a `<script type="module">` importing `/runtime/beet-site/browser/main.js?build=<cid>`: fetch the referenced URL and confirm `200`, and confirm the only `<script type="module">` of any other page is the thin runtime's, `/runtime/beet-thin/`. [`tests/site.rs`](../../../tests/site.rs) covers the in-process wiring and its `only_the_live_pages_boot_on_load` sweeps every page in a browser. A legacy wasm path serving successfully suggests a stale or incorrectly borrowed file under `site/assets`, since pulling assets does not prune that tree.

A cache hit never runs the Worker, so a header the Worker sets is proven on a miss, and a row asserting what leaves the edge reads it on a `HIT`. A `HIT` on a response the site declares no `Cache-Control` for is a failure, since such a response leaves the Worker `no-store`.

## b. Browser

With Chromium and `chromedriver` on `PATH`, run the committed test, setting `BEET_BASE_URL` to the target and `BEET_STAGE` to its stage:

```sh
BEET_STAGE=<stage> BEET_BASE_URL=<BASE_URL> cargo test --test site_browser \
  --features router,json,testing,webdriver -- --include-ignored
```

On a deployed stage, load `/docs/design/logo` until its pictures are drawn, then run the test: it measures a warm site. A new release's files are not at the edge yet, and the first load of a page whose pictures the browser draws can outlast the 30 s the test allows (about 35 s with nothing cached on 2026-12-30, two releases alike). Time that first load by itself and record it as the cold one. A load begun as the Worker switches may still be answered by the release before, so match the `build=` of the page's `main.js` to the new release's before calling a time its own. A case that fails on a cold page is run once more warm before the release is blamed.

Use `cargo-queue` for the test when available. Confirm the case actually ran: it skips when `BEET_BASE_URL` is unset. On local, rebuild with `just build-wasm-site` before testing. [`tests/site_browser.rs`](../../../tests/site_browser.rs) is the source of truth for live counter clicks, link navigation, asset responses, stage-specific docs visibility, desktop layout, and mobile overflow. Do not ignore client errors or failed subresources. Extend the test rather than adding an ad hoc duplicate.

## c. Screenshots

Capture `/`, `/docs/design/counter`, and `/docs/design/color_schemes` in default, light, and dark schemes. Save the PNGs in `.agents/tmp/` and inspect them, not just the command result. For example:

```sh
cargo run -p beet-cli -- screenshot \
  '<BASE_URL>/docs/design/counter?color-scheme=light' \
  --output=.agents/tmp/<step>-counter-light.png
```

Check typography, controls, and layout, and verify that light and dark differ. Default follows the OS scheme, so it can match light in headless Chromium. Third-party embeds may paint after capture. Also capture `/docs/design/table` at 1280 and 1920 pixels wide (`--width=1920` for the latter) and confirm tables fit the article and the sidebar matches the width on prose pages.

## d. SSH

Follow [SSH verification](ssh-verification.md) on the TUI port. Check the pinned fingerprint and run `ssh.sh` for navigation, concurrent sessions, counter state, no-PTY behavior, and images. The management port is not a substitute for this check. Across a deploy that replaces the box, the fingerprint read after must equal the one read before, and both the site record's.

## e. Cross-transport analytics

One database, two writers: the Worker records `Web` events into its object directly, and the box records `Terminal` events into the same object through the Worker's signed mount. Query the summary before checks b to d and again afterwards, through the same signed mount the box writes through:

```sh
cargo run -p beet-cli -- analytics summary --store=sqlite:target/stores/TABLES/root.db   # local, native, while serve holds the site lock
just beet-site --stage=<stage> --service-access=remote analytics summary                     # local Worker, dev and prod
```

On local, query from the workspace entry while the server holds the site-entry lock. On dev and prod, wait until any running deploy exits before querying through the site entry. The event total must increase and prior events must remain visible. The summary must contain page views for the paths visited, both `Web` and `Terminal` client kinds landing after the baseline, and a country for web visits on dev and prod, which the Worker reads from `request.cf.country`. A fresh cloud stage can already have events from internet probes, so check the delta rather than assuming a zero baseline. For zero events or 5xx responses, read the Worker's log (`wrangler tail beet-site--<stage>--site`) and the box's (`just beet-watch --stage=<stage>`) for the analytics writes, searching request status lines such as `-> 5[0-9][0-9]` rather than a bare `500`, which also matches durations. A `401` from `_tables` in the box's log means the box and the Worker hold different runtime keys.

The fast in-process check is `just test-site` and `cargo test --test beet_site_analytics --features router,json,fs,testing,sqlite`. It does not replace the live cross-transport check.

## f. Nightly rollup

The `rollup-daily` cron trigger on the Worker (`0 3 * * *`, UTC) dispatches `analytics/rollup` into the entry's commands, a partition action that runs inside the tables' object. `analytics rollup` by hand sends the same request to the same object.

- **The trigger.** Confirm the Worker's deployed config lists the trigger (the `triggers.crons` of the `wrangler.jsonc` the deploy wrote, or the dashboard's Triggers settings), and after the next 03:00 UTC that the run succeeded: the dashboard's past cron events show it with no error, and the summary gains the aggregate for the day just completed. Under `wrangler dev`, fire the real handler with the schedule's own expression (`curl 'http://127.0.0.1:8787/cdn-cgi/local/scheduled?cron=0+3+*+*+*&format=json'`, as `rolls_up_from_a_cron_trigger` does). A deployed trigger cannot be fired on demand, so on dev the check spans one 03:00 UTC.
- **The job, by hand,** on local and dev: with a fixture event dated yesterday, `just beet-site --stage=<stage> --service-access=remote analytics rollup --keep-days=0` writes the day's aggregate rows, archives `analytics/events/<date>.db` to the cold archive and retires the archived rows. Reopen the archive (`analytics summary --store=sqlite:<downloaded file>`) and confirm it holds the day's events. A repeat reports `0 days`. The cold archive's lock refuses an overwrite of a file younger than 30 days, so `--full` over an archived day fails within that window by design.
- **Prod** is read-only: confirm the trigger exists and that the last night's run wrote its aggregate. Never inject test events or run with `--full` or `--keep-days` on prod.

A failed cron, error `1102` or "Worker exceeded resource limits" on any run means Workers Free, the plan the site runs on, is breaking. Record which duty broke and do not retry it into a pass.

## g. The object path

Each partition is its own Durable Object, and the mount refuses what the runtime key did not sign.

- **Local Worker and dev:** run the table conformance suite through the Worker's signed mount in a partition of its own, then an unsigned read and write of it refused `401`, with `tables/conformance`: `just beet-conformance --stage=dev` on dev, signed with the key the stage's secret store holds, and on the local Worker `cargo run -p beet-cli --features testing -- --stage=local tables/conformance --mount=http://127.0.0.1:8787/_tables` from the workspace entry, since `local` holds the site's compile lock, signed with the shell's `BEET_RUNTIME_KEY`. In-partition actions under concurrency, every write landing once, are the fixture Worker's (`runs_in_an_object` of `beet_router`, the `workers-deploy` plan's `scripts/run_router.sh`), run locally against the same build, since the site's Worker declares no test actions; on dev the in-partition path is the rollup's, check f.
- **Prod:** a signed read only (`analytics summary` through the mount, check e) and an unsigned request refused (check a's row). The conformance suite writes partitions of its own, which would stay in prod's namespace, so it never runs there.

## h. The PDS boundary

A published release is the account's public repo, readable with no credential and verified by cid.

- **Anonymous fetch.** Read the release record from the Worker's public `/package` mount with no credential (`curl <base>/package/records/org.beet.release/<package>:latest.cbor`), then boot a native runtime from that url alone, pinned to the cid the deploy logged (`--package='<the deploy's BEET_PACKAGE, its pds= replaced by <base>/package>' --package-cid=<cid>`), and confirm it serves `/`.
- **Refusal.** Local and dev: a runtime refuses a release whose scene blob was altered in the store, naming the cid and what the bytes hash to (natively, `boots_the_release_and_refuses_altered_bytes`; through the Worker, an altered blob in the local bucket: the main entry's scene, `blobs/<cid>` through `/cdn-cgi/local/explorer/api/r2/buckets/<bucket>/objects/<escaped key>`, booted with a fresh `XDG_CACHE_HOME`, since a cid already in `~/.cache/beet/blobs` is read from the cache and never refetched, then restored byte for byte). Prod: the same boot pinned to a cid the release does not have is refused naming both cids. Nothing in prod's bucket is altered.
- **Export.** `just beet-site --stage=<stage> --service-access=remote tables/export --dest=fs:.agents/tmp/<step> --path=tables.db` writes the declaration's own partition as one SQLite file, and `analytics summary --store=sqlite:.agents/tmp/<step>/tables.db` reads the same totals as check e's last read.
