# beet-cli

The `beet` command-line interface: a beet runtime, the binary that runs a package.

Like a game engine, the binary is unopinionated. It links a library of
capabilities (registered reflect types) but ships zero behavior, so opening it
does nothing until you supply an entry. On startup it discovers `main.bsx` (or
`main.json`) by walking the cwd's ancestors, with `--entry=<path>` as
an override. It parses argv once into a request the loaded tree consumes, builds
the entry through the unified loader, and lets its load verb (`CallOnReady`) call
the entry's own action with that request: a script runs and exits, or a server
entry fans the request out to the servers it declares, each dispatching down into
its router child. A one-shot streams its response and exits; a long-running server
parks its boot call to keep the process alive.

There is no built-in command, route, host, or retained state. The dev commands
below are capabilities beet's own `main.bsx` wires as routes, so
`beet run-wasm <module>` discovers that entry and dispatches the route. A no-code
site (eg `examples/beetmania`) declares its own servers and commands in markup, so
`cd examples/beetmania && beet serve --server=http` serves it.

| Capability | Description |
|------------|-------------|
| `run-wasm` | Cargo runner for `wasm32-unknown-unknown` targets |
| `build-wasm` | Build a wasm module and its bindings |
| `check` | Lint a no-code site's routes, answering its diagnostics (`path:line:col`) as a page, or a JSON list with `--accept=application/json`, exiting nonzero on an error |
| `render/*package` | Render a package's page in one shot, no server: `--route` one page to stdout, else every public page into `--out`, as `--accept` negotiates (`text/vnd.beet.charcell` plain glyphs, `text/markdown`, `text/html`, ...), `--cols` the charcell width, `--island-fallbacks` each server island's fallback; `--document` renders one document of the package instead, built beneath its root; `image/png` draws the outermost `<svg>` at `--time` (`0s`), `--width` (`1280`) and `--height`, or a sheet of frames for several `--time` or an `--interval`, in `--columns` (`4`) of `--width` (`480`), in `--color-scheme`, its text in the faces the package declares (`beet_vector`'s README, "Timeline frames") |
| `schema/:name` | Describe a component, resource or template by short name or def id: its fields, their kinds, defaults and docs, as a page or JSON |
| `compile` | Compile a package's branch into its scene records and package record, in the package's space under its own folder's `.beet/pds/`, where a launch of it compiles too (`--branch`; the launch's `--package` selects the package store); the package record names the git commit compiled, and the release pins are kept in `derived/dependencies.json`, committed |
| `release` | Compile, then freeze the package record as a release at its version in the package's space, never rewritten (`--branch`) |
| `publish` | Release, then copy the release byte for byte to the account's public repo with its scenes and blobs (`--branch`, `--as-home` for the home record, `--dry-run`) |
| `verify` | Compile a package's branch afresh into memory and compare it with a release (`--release=<version or cid>`, `--branch`): every file, scene and component by cid, the records' times, sources and versions set aside, listing the files packaged though ignored and the patches the release was resolved with, which a checkout of the commit lacks; differences exit non-zero |
| `diff` | What changed between two versions of a package (`--before`, `--after`, each a release by version or cid, or the store uri of another copy of the package store, `--after` the sources as they stand when absent): each file, scene and load set by path with its cid on each side, then each other component, with `--bodies` each changed scene's entities and components at the line their source writes them, with `--view` every public page of both painted as plain charcell at `--cols` and compared per route (a unified text diff and the rows restyled), with `--png` (the `webdriver` feature) each changed route captured in a browser before and after with their delta, under `--out`, and with `--resolved` in place of `--before` and `--after` the sources against themselves with the branch's patches laid, listing each patch with its status, orphaned and shadowed among them; differences exit non-zero, under `--view` a changed route |
| `edits/list`, `edits/set`, `edits/discard` | The patches an editor laid over a package's sources, listed by target and op with whether each applied, is shadowed or orphaned and whether its source changed under it since, one written at a scoped address as the scene editor writes it (`--value=<json>`, merged over a set already there, refused where it would not apply), and discarded by document path or by one patch's target, restoring what the source compiles to; each takes `--branch` and compiles first as a launch does, into the entry folder's `.beet/pds/`, where the patches live and travel by sync, never by git |
| `export-pdf` | Render a route to PDF |
| `store-sync` | Sync one store into another, any two store uris; `projection:<package uri>` reads a compiled package as text by path (`PackageProjection`): its files, its scenes as compiled and as resolved, each patch the branch keeps with its status and every other record of its space, so a mirror of it is a checkout to grep and diff |
| `qrcode` | Write a QR code png (`qrcode` feature, off by default) |
| `vault/*` | The age identity (`keygen`, `backup`, `restore-identity`) and any age file by path (`encrypt`, `decrypt`, `rekey`); `vault` feature |
| `secrets/*` | The entry's secrets document (`ls`, `get`, `set`, `rm`, `rekey`, `check`, `exec`); `vault` feature, see [Secrets](https://beet.org/docs/secrets) |

```sh
# links the capabilities; beet's own main.bsx wires the dev commands as routes
cargo install --path crates/beet-cli

beet run-wasm <module.wasm>               # eg the wasm test runner
cd examples/beetmania && beet serve --server=http
beet render examples/beetmania --route=/recipes/borscht --accept=text/vnd.beet.charcell --cols=80
beet check examples/beetmania --accept=application/json
beet schema Theme
```

## Entries

`--entry` accepts an entry file (`--entry=examples/hello/main.bsx`) or a directory probed for `main.bsx` (`--entry=examples/hello`); with no `--entry`, discovery walks the cwd and its ancestors.

An entry loads through its **package store**, the process's one canonical store (`--package` / `BEET_PACKAGE` picks the backend, defaulting to a filesystem store at the entry directory; `--package=s3://<bucket>` is what a deployed box launches with, `--package=https://beet.org/package` pulls a published site into this process). `--replica` / `BEET_REPLICA` replicates it into a local store (`--replica=fs:<dir>`, reads local first, edits local until pushed), so a process on a repo it does not own keeps its edits rather than writing back; a browser on a remote repo replicates it into IndexedDB by default (`StoreReplica`, `beet_net`'s README). The built root carries the composed store marked `PackageStore`, so everything below resolves content by ancestry and a second package store anywhere in the world is an error.

A runtime runs from records alone. The entry's folder is its package's root, holding the package's files: a *file* is any path in it and a *document* one a parser reads, which compiles into a *scene*, a content-keyed scene body. `beet --entry=..` compiles the package's `main` branch into its space under the entry folder's `.beet/pds/` (the *package record*, that branch compiled, beside its scene records), reads the package record back, verifies it and activates the entry from it, every scene fetched by cid through a cache in `~/.cache/beet/blobs` and hashed before it is used; a store the process only reads (a bucket, a served `/package`) loads the compiled form its publisher wrote beside the sources. A runtime with no compiler loads a package someone compiled: `--package=at:space/<did>/org.beet.space.package/<name>` reads a branch from the package's space, `--package=at://<did>/<name>` a *release*, a package record frozen under its version, from the account's public repo (`@<version>` for another than `latest`, `?pds=<store uri>` for a PDS emulated in a store, ie `?pds=fs:.beet/pds`), and reads the package's plain files through the same records. A package's files are its folder's but its hidden paths, what its entry's `<PackageIgnore>` leaves out (the workspace's `.gitignore` by default, then the paths it names) and any folder holding a manifest of its own (another entry or a `Cargo.toml`), so the workspace root, this CLI's package, lists its `main.bsx` and little else (`<PackageIgnore paths={["examples/", "tests/"]}/>`). A path outside the package (the build's `target/wasm`) is a store of its own, `<ServeRuntimes/>`. Live reload watches the store's local root when it has one (a self-rooted store watches nothing). The loader is `beet_scene`'s `load` module, the launch `beet_router`'s `launch` module.

`--watch` is the dev loop, live reload as a person sees it: the entry's directory is watched, so a save is the package store's change. The package compiles again, lowering the edited document alone, every patch the scene editor wrote laid over its document's new scene until it is discarded, and every live instance of what changed reloads, a document referencing a changed file (a stylesheet) with it; an edit to `main.bsx` reloads the entry itself, its servers closing and rebinding. A page activated per request is simply the next request's, a terminal repaints its current page, and every client of the `<ClientIoRoute/>` channel hears the change: a page with no runtime reloads itself, and a browser runtime compiles the package again in the tab and reloads what changed in place, with no page load. The round trip is proven in a real browser by `tests/live_reload_browser.rs`.

A misspelt flag is refused rather than ignored: every `CliServer` is strict, so `beet --entry=site all/deploy --elevate` answers ``unknown param `--elevate`, did you mean `--elevated`?`` and exits `64` before anything runs, as does a misspelt command (`beet --entry=site serv` asks ``did you mean `serve`?``). A declared param missing or malformed exits `64` too, naming its type and doc line (`beet s3-sync` answers ``missing required param `--src` ``), as does a malformed launch knob (`beet --port=abc`). The launch only knobs (`--entry`, `--package`, `--stage`, ..) are the launch's own and never reach a command, so a command loading a package of its own names its store `--package-store`; the root `--help` lists them under **Launch**, a command's `--help` what it takes. The mechanism is `beet_router`'s README, Params.

An entry declares its build requirements with `<RequireCfg cfg="feature:thread && feature:sockets"/>`, which errors when the running binary does not satisfy them, the check a load set's requirement makes before any body is fetched. A runnable documented command is therefore plain `beet --entry=..`: the entry's own `<RequireCfg>` is the verification mechanism.

## Downstream binaries

The stock `beet` binary resolves the types beet itself registers, so a workspace that names only those runs through it. A workspace that EXTENDS beet (its own `#[action]`s, deploy blocks, reflect components) builds a binary of its own, because no beet build can know those types: an entry naming one warns, holds it in the entity's `Unregistered` and runs a tree with that behavior simply missing.

Such a binary is a thin `main`, and it depends on the `beet` facade alone. Compose `BeetPlugins`, the binary's capability plugin, and `LaunchPlugin`:

```rust,ignore
use beet::prelude::*;

fn main() -> AppExit {
	let mut app = App::new();
	app.add_plugins((BeetPlugins, MyCratePlugin, LaunchPlugin));
	// this binary's enabled cargo features, read from its manifest; an
	// unprefixed `<RequireCfg/>` resolves against them
	app.world_mut()
		.spawn(crate_registration!().with_skip_prefix());
	app.run()
}
```

It then has the same entry resolution, load and process lifecycle this binary has. What it does NOT get is the dev commands below (`run-wasm`, `build-wasm`, `check`, `export-pdf`, …), which are `CliCommandsPlugin` and live here; this binary adds it alongside its other plugins, exactly as a downstream binary adds its own plugin.

## Development

- when editing rust, run the workspace CLI: `cargo run -p beet-cli --features=feat1,feat2 -- arg1 arg2`
- when editing bsx files, use the installed `beet`: `just install-cli`
- the wasm test runner (`.cargo/config.toml`) and the `build-wasm-*` recipes run this tree's `beet-cli` through `cargo run`, never the installed `beet`, which is only as current as its last install

## Browser binaries

A browser tab is a beet runtime launched by a page. A package declares the runtimes it ships under its `<Package>`, `<Runtime name="beet-ui" platform="browser" features={["web_ui"]}/>`, the manifest its package record carries (`ExportRuntimes`), each with the crates its features give, expanded at compile through the compiling binary's own registration. The compile chooses the one the entry runs on per platform (`EntryRuntimes`): the first meeting the entry's requirement among the package's own runtimes, then each direct dependency's in declaration order (a `runtime_priority` dependency first), refusing the compile where every runtime for a platform falls short. Each is built into the package at `runtime/<name>/<platform>/` (a browser's `main.wasm` beside its glue `main.js`, a native `main`) at exactly its declared features by `beet build-runtimes <entry>` (`--name` for one), and its files enter the package record's `Files` like any file, so `<ServeRuntimes/>` serves each from the records at the same url path, hashed against the cid the record names and refused where the bytes moved, with the manifest at `/runtime`. The served page carries its launch in a `<Wasm package="/package" server="dom"/>`: the loader boots the entry's browser runtime, each file named by its cid and the module fetched with that cid's integrity, and a `<script type="application/vnd.beet.bootstrap">` beside it carries the launch's argv, which the binary appends to its location's own, so `--package`/`--entry`/`--server` reach `BootstrapConfig::get()` and the entry's start request through the one channel every target reads. `home` is an http store, the site's own `<ServePackage/>` (on a runtime booted from records the repo they were read from, which the tab boots by record), read through `HttpStore` and replicated into IndexedDB (`--replica`, defaulting there for a remote repo in a browser) so a visitor's edits land locally and every later boot reads them; the entry then resolves and builds through the same `LaunchPlugin` path as the terminal and the server. `server="dom"` boots the entry's `DomServer`, the browser's surface, with an in-world navigator at the page's own url; a page naming no server boots the entry headless. The DOM host adopts the served page rather than repainting it (node for node, a mismatch replaced in place; its paint line reports what was adopted, replaced and patched), so booting is invisible, and what was clicked while the wasm loaded replays once it has. Once booted, a plain click on an internal link the world painted is followed in world with no page load, the tab's history following, and Back returns in world; a modifier click, a link elsewhere, to a file, with a `target` or a `download` keeps the browser's behavior. Whether a page boots at all is its `BootPolicy`: a type whose behavior needs a live world (a binding to a document, an event script, a stored document) says so (`NeedsRuntime`), the compile hoists the eagerest need into each load set (`LoadSet::boot`), and a page boots as its load set and its layouts need, so a page holding none ships no loader. A page, its route or an ancestor route may place a `BootPolicy` that wins: `BootPolicy::Intent` holds the loader until the first click or toggle of an element marked `data-beet-boot` (an `EditButton`, which needs that much itself), so a static page loads nothing until someone reaches for edit mode. A page booting an entry of another package names the runtime that boots it, `<Wasm runtime="beet-full" package="/examples/action" entry="malenia.bsx"/>`, one its own package serves, and boots at once.

A page load is answered local first, by a beet runtime in the origin's service worker (design item 125). An entry declares its worker with a `<ServiceWorker runtime="beet-sw" package="/package" entry="main.bsx"/>` beside its `<ServeRuntimes/>`, which serves the worker's script beside the runtime it boots, at `/runtime/beet-sw/browser/worker.js`, scoped to every page, and a page registers it with a `<ServiceWorkerScript/>` in its head; a page carrying none gets none, and an insecure origin (anything but `localhost` and https) registers nothing and loads as a plain page. The worker is the entry again with no DOM, its transport the `fetch` event, reading the same replica the tab writes, linking and rendering a package someone compiled and never compiling or writing. It answers only a navigation to a page its router serves; the package mount, the wasm and its glue, the `ClientIo` socket, a route only the server has (`/status`, a server island and its script under `/_server-islands`) and every request but a read reach the network untouched. A browser whose replica holds no edits of its own (its edited state, mirrored in IndexedDB) is answered by the network through the navigation preload, so a first visitor never waits on a cold worker, and the worker renders the page behind it so a page visited serves offline; a returning editor's navigation waits for the worker and never reaches the origin, so a page created in the tab reloads as a page and an edited page is served with its edits, adopted untouched by the tab's runtime. The tab stays the one writer and announces each write, and the worker reads its package record again on each navigation it answers. A new build is a new script, so the browser installs the new worker at its next check.

Five browser runtimes span the range, each built with its recipe into the example packages that declare it: `just build-wasm-min` (`beet-min`, the smallest binary that is still a beet runtime in the browser, compiler included), `just build-wasm-sw` (`beet-sw`, the service worker, the `web` base with no compiler, exporting the `respond` its script calls), `just build-wasm-ui` (`beet-ui`, the scene editor and the `bx:on<event>` scripting seam over the iframe backend, no JavaScript engine), `just build-wasm-render` (`beet-render`, the windowed wgpu stack in a tab: GPU via WebGPU when the browser grants an adapter, GPU-less otherwise) and `just build-wasm-full` (`beet-full`, every feature a browser binary can boot with). They are build outputs under the `wasm-release` size profile, gitignored and never stored or synced: every consumer builds what it boots first (the browser checks and suites through their recipes), and a deploy shipping one builds it into the package with `<WasmRuntime package=".."/>` before publishing. Their feature sets are `web_min`/`web_sw`/`web_ui`/`web_render`/`web_full` in `crates/beet-cli/Cargo.toml`, whose comments carry the remaining exclusions and why, each named once on its `<Runtime>`; a narrower set in between gets its own runtime rather than widening `min`. A runtime composes features onto a set where it needs one more: beet.org's `beet-site` is `web_ui` with `quickjs`, the embedded engine, so its pages' scripts run in the one engine its build and its terminal run them in (`just build-wasm-site`). `build-wasm` itself is target-agnostic, so package/features/out are always explicit, never defaulted to a beet binary, and it reports each artifact raw and brotli-compressed, the latter what a static host sends.
