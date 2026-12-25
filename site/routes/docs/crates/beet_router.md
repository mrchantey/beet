+++
title = "beet_router"

[RouteMeta]
visibility = "unlisted"
+++

# beet_router

`beet_router` is the semantic layer between a package's routes and the surfaces it speaks through. A router is an entity hierarchy: each route is a child carrying a path pattern and an [`Action`]. A request arrives, whatever its transport, and is matched against the tree and dispatched to the action that fits.

Because the routes know nothing about where a request came from, one set of routes serves a command line, an HTTP server and an interactive prompt at the same time. An entry declares every IO layer it can speak through (`CliServer`, `HttpServer`, `ReplServer`, ...) and `--server` picks which of them act; the routes do not change.

```rust,ignore
use beet::prelude::*;

fn setup(mut commands: Commands) {
	commands.spawn((
		// declare the IO layers; `--server` picks which of them act
		(CliServer::default(), ReplServer {
			default_boot: false,
			..default()
		}),
		CallOnReady::on_spawn(),
		// the dispatch host is a child: route lookup plus the built-in
		// routes, wrapping the user routes declared as its own children
		children![(Router::with_defaults(), children![
			route::exchange("", Action::<(), &str>::new_pure(|_| "hello world")),
			route::exchange("about", Action::<(), &str>::new_pure(|_| "about")),
		])],
	));
}
```

Routing is where one set of routes serving many interfaces becomes concrete, and it does more than dispatch. It can serve a package's pages as routes (`<RoutesFolder>`), render route output into [beet_ui](/docs/crates/beet_ui) scene trees, export a static site, and run on `no_std` targets through an embedded route core. The website you are reading is one such router rendered to HTML.

A route answers a page per request, a package document's scene (`ScenePage`, one per page a `<RoutesFolder/>` serves, read off the package record) or the route's own `<template>` (`PrefabPage`, one per surface viewing it), or one live tree every request shares (`FixedPage`). A page built for a navigator's surface is live, held and repainted, and one built for an http request is rendered once and released. The crate's README, "Page routes", is the reference.

In a browser, a page boots a runtime only where it needs a live world. A page whose scripts only set its user's values needs none where the package ships a thin runtime beside its full one: the server names in the page's head what it shows and runs, and a few kilobytes of script serve it, as [runtime tiers](/docs/runtime-tiers) specifies. On this site the [counter](/docs/design/counter) and the header's scheme toggle are such. Any other page holding an event script, a binding to a document or a stored document carries a loader, the `<Wasm/>` its layout places, and the runtime booting on it adopts the served page as it stands, so a visitor never waits on wasm for a page that is not blank. A page of prose boots nothing on load, though a live control it carries, ie an edit button, holds its loader until its user reaches for it.

A page load is answered local first. A page that boots a runtime in the tab reads its package through a fork in the browser's own store, and the origin's service worker runs the same entry with no DOM, so the page the browser loads is the page as that browser sees it: a page created in the tab reloads as a page, a returning editor is served their edits, and a page visited serves offline where the package asks for it with `offline=true`. The worker answers only a navigation to a page its router serves, and every other request, a file, the package itself, a route only the server has (a server island or a page load's record among them), reaches the network untouched. An entry opts in with `<ServiceWorker/>` in its router, beside the `<ServeRuntimes/>` that serves every browser runtime at `/runtime`, and `<ServiceWorkerScript/>` in a page's head, and a page carrying neither loads as a plain page does. The [beet-cli README](https://github.com/mrchantey/beet/blob/main/crates/beet-cli/README.md#browser-binaries), "Browser binaries", is the reference.
