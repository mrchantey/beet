+++
title = "beet_router"

[RouteMeta]
visibility = "unlisted"
+++

# beet_router

`beet_router` is the semantic layer between an application and the interfaces it speaks through. A router is an entity hierarchy: each route is a child carrying a path pattern and an [`Action`]. A request arrives, whatever its transport, and is matched against the tree and dispatched to the action that fits.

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
		// the dispatch host is a child: route lookup plus the built-in app
		// routes, wrapping the user routes declared as its own children
		children![(Router::with_defaults(), children![
			route::exchange("", Action::<(), &str>::new_pure(|_| "hello world")),
			route::exchange("about", Action::<(), &str>::new_pure(|_| "about")),
		])],
	));
}
```

Routing is where one set of routes serving many interfaces becomes concrete, and it does more than dispatch. It can serve a package's pages as routes (`<RoutesDir>`), render route output into [beet_ui](/docs/crates/beet_ui) scene trees, export a static site, and run on `no_std` targets through an embedded route core. The website you are reading is one such router rendered to HTML.

A route answers a page per request, a package document's scene (`ScenePage`, one per page a `<RoutesDir/>` serves, read off the package record) or the route's own `<template>` (`PrefabPage`, one per surface viewing it), or one live tree every request shares (`FixedPage`). A page built for a navigator's surface is live, held and repainted, and one built for an http request is rendered once and released. The crate's README, "Page routes", is the reference.
