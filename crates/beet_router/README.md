# beet_router

An opinionated semantic layer between a package's routes and its surfaces.

A router is an entity hierarchy: each route is a child carrying a path pattern and an [`Action`]. Incoming requests, whatever the transport (CLI args, HTTP, a REPL), are matched against the tree and dispatched to the matching action. The same routes therefore serve a command line, an HTTP server and an interactive prompt with no changes.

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
		// the dispatch host is a child: route lookup plus the help and
		// navigation middleware, wrapping the routes declared as its children
		children![(Router::with_defaults(), children![
			route::exchange("", Action::<(), &str>::new_pure(|_| "hello world")),
			route::exchange("about", Action::<(), &str>::new_pure(|_| "about")),
		])],
	));
}
```

Beyond dispatch it provides rendering route content into [`beet_ui`] scene trees, a package's pages served by `<RoutesFolder>`, and an `embedded` route core for `no_std` targets.

The scene editor serves on a route of its own, `<Route path="edit" {SceneEditorPage}><SceneEditor/></Route>`, its target the url's `document` and `entity` params, so opening it is navigating there and a reload, Back or a shared link reopens it.

The `testing` feature is the acceptance harness: a case written once as an `async fn` over `impl SurfaceHost` runs in an in-process terminal (`TuiHost`), on the pixels a window shows (`PixelHost`) and, with `webdriver`, in a real tab (`BrowserHost`), `on_every_surface!` instantiating it per surface (the `testing` module docs).

## Params

A request param is an input to whatever runs. An extractor declares a param by taking it. A route's params are the union over everything that runs for it, collected into one `ParamsPattern` that `--help`, the strict refusal and the `400` explanation all read, so none of them can disagree with what the route reads.

A request's params are its occurrences in the order written (`RequestParams`), each a key and one of four inputs, spelled alike on the CLI and in a query: `--key` bare, `--key=text`, `--key:=json` and `--key:=` a removal. There is no space form, so `--key value` is a bare key and a positional. A dotted key sets a field of a param (`--stem.height=0.8`). What an extractor reads is its `ParamContract`, and resolution applies the occurrences in order to one value under it, scalars last wins: the grammar, decoding and resolution are `beet_core`'s `types::params` module docs. A route's path captures (`:id`, `*entry`, or `@:handle` and `:name.json` with fixed text around the capture, matched and not captured, which a static route at the same level answers before) are a source of their own beside the params, `RequestParts::captures`, applied before them, and a request setting a captured param is refused.

A route's pattern is composed: the segments of every ancestor `<Route path>` up to its url space's root, then the entity's own, then its action's path params in argument order (`#[param(path)]`, `beet_action`'s README, "Params: declare by taking"). `<Route path="secrets"><Route path="get" {SecretsGet}/></Route>` over an action taking `#[param(path)] name` answers `secrets/get/:name`, and `<Route path="users/:user" {UserPosts}/>` over one taking `post` answers `users/:user/:post`. A capture the scene names is read by the content beneath it, ie `<RequestPost text="review {document}"/>`, and one the action names by its body. The tree build (`RoutePatternQuery`) refuses what cannot be one pattern, naming the route and whoever wrote each half: two captures of one name, anything after a greedy segment, a required segment after an optional one, and a flag named as a capture is. It refuses a route no request can be answered by too, a typed action mounted with no exchange adapter, naming the fix.

Routes sit side by side in a url space by precedence (`PathPatternSegment::precedence`): at each segment a named one is tried before one with fixed text around its capture, and that before one capturing anything, a path the first goes no further with being the next's. So a folder's pages and files share its path, the page answering first: beside `<RoutesFolder src="."/>`, `<Route path="designs" {ServeBlobs} {FolderPath("designs")}/>` serves `designs/board.png` and `designs/board/plan.png` where `designs/board.md` is the page at `designs/board`. Two routes neither of which comes before the other clash (`RouteClash`), ie two pages at one path, or `:name` beside `*path`: the first is served, the second left out, and the error names both and where each is written. A package still loading fails its load on one, so `check`, `serve` and `--help` each end with it, and one already serving, ie edited under `--watch`, warns and serves on, the route that stood keeping its path.

A path param is positional and never a flag: `--help` lists it under its route with its type and doc line, and `--name=x` for the route's `:name` is refused as positional. On a command line everything after `--` is taken as written, never as a flag: a route taking `nested_args` or `AnyParams` reads it there, and otherwise it fills the route's greedy capture, so `post/main -- '--new is a flag'` reaches `post/main/*text` whole. A url spells its whole path, so its query never adds to it.

An extractor takes its params in its signature. An `#[action]` argument `#[param] fix: bool` takes one param, its doc comment the `--help` description; `entry: Params<EntryParams>` takes every field of a `Reflect` group, a named type existing only when more than one extractor takes it; `any: AnyParams` takes every param the request carries, and `AnyParams::undeclared(&pattern)` is what nothing on the route names. An action taking params and naming no input reads them off the `RequestParts`. The macro turns that one statement into both the read, parsed off the request before the body runs, and the declaration, so nothing is declared in one place and read in another (`beet_action`'s README, "Params: declare by taking", is the macro's side).

A declaration has a scope (`ParamsScope`), decided by the extractor's type. A plain action's scope is the route it sits on, landing its `ParamsDeclaration` in `RouteParams`; middleware and servers scope every route at or beneath them, landing in `SubtreeParams`. The macro infers the scope from a `Next` in the input, so `HelpHandler`'s `#[param] help` reaches every route beneath its router. A hand written extractor declares from its plugin, `app.install(SubtreeParams::declare_on::<Server, T>())`, landing on every entity `Server` is inserted on: a `CliServer` takes `--accept` and `--server`; `HttpServer`, `TuiServer` and `SshTuiServer` take `--server` and the bind knobs `--host --port --ssh-port --path --tls --tls-dir`; whatever themes a page (a `Layout`, `HelpHandler`, a `TuiServer`, an `SshTuiServer`) takes `--color-scheme` under the name `PageClasses` (`PageClasses::declare_scheme_on`); and a `TuiServer` takes the dotted group `--theme.<key>` under the name `SessionTheme`, the session's own theme keys (`SessionTheme::declare_on`). An extractor built from data pushes from its own hook (`ExchangeGroup`'s `force_param`), and a closure route declares by hand with `RouteParams::new::<T>()`.

The exchange adapter is an extractor too. `route::exchange` and `#[action(exchange)]` adapt a typed handler by converting the request through `FromRequest` and its output through `IntoResponseWithRequestParts`, and each trait's `params()` declares what its conversion reads, pushed at route reach beside the route's own (`route::exchange_params`, hooked by `route::declare_exchange`). `PageRequest` declares `RenderParams`, so every scene route takes `--root`, `--media-ingest` and the markdown target's `--frontmatter=toml|yaml`, as does a `DataPage`, whose scene renders as a page does, and a `Params<T>` input declares its group: one params mechanism, as an argument or as the input.

One collector computes a route's pattern. `ParamsQuery::of(route)` runs per route at every `RouteTree` rebuild, the pattern landing on `ActionNode::params`, and unions three clauses: `SubtreeParams` on the route and every ancestor; `RouteParams` on the route; `RouteParams` on its steps, every descendant that is neither a route (no `PathPartial`) nor beneath one, plus each member of a `Group` a `RunGroup` there runs by reference, wherever it is authored.

```bsx
<CliServer always=true {CallOnReady}>
<Router {HelpHandler}>
	<Route path="build-wasm" {BuildWasm}/>
	<Route path="audit" {ExchangeSequence}>
		<ZoneAudit/>
	</Route>
</Router>
</CliServer>
```

Here `build-wasm` takes its own `--profile --features ..`, `audit` its step's `--fix`, and both inherit `--help` and `--color-scheme` from the router and `--accept --server` from the server; neither takes the other's. One key of one declaration (schema and type) declared twice is two extractors of one param, kept once. One key of two schemas or types is a conflict, and a param named after a launch only knob (`--entry`, `--required-features`, ..) never arrives, since `BootstrapConfig::strip` takes those out of the process request before the `CliServer` sees it; either fails the tree build.

Every `CliServer` is strict: it requires `RejectUnknownParams`, with no opt out, because a misspelt flag silently skipped is a different command run. It holds what a person typed and nothing else (`TypedAddress`): a command line, and the page one opens in a terminal or over ssh (`ssh -t <host> /docs`). A link is no command line, so over http, and for a page moved on to, an address adding `?utm_source=..` opens, in one router serving both (`(CliServer, HttpServer)`) too. Once routed, a command line in a strict url space carrying a param its route's pattern does not hold is answered `400` naming each one and the declared param it most plausibly misspells, then pointing at the route's help: ``unknown param `--elevate`, did you mean `--elevated`?``, then `` `deploy --help` lists the params it takes ``. An unmatched path misspelling a route is refused the same way (``unknown route `serv`, did you mean `serve`?``, `RouteTree::closest`), and a path stopping short of a route's positionals is answered with what it takes (``the route is `secrets/get/:name` ``, `RouteTree::incomplete`), any other left to the not-found answer. A lenient command takes `any: AnyParams` and refuses nothing, ie `run/:route`, which forwards the request to a device's route; a route run inside its package's tables (`PartitionAction`) is checked by its own url space before it is sent there, so a command line's param the action does not take is refused before anything runs. The marker governs only the url space it heads, the router it sits on or the one beneath the server it sits on: a nested `Router` is its own url space, strict only where it says so.

A param the request got wrong, a required one absent or a value its type cannot read (`--port=abc`), is a `ParamError`, the caller's error rather than the server's: a routed one answers `400` naming the param with its type and doc line as `--help` lists it, then pointing at the route's `--help`. A params type the parse cannot read at all, a field with no authored form, is the route author's error and stays a `500`. A CLI exits `64`, a usage error, on any `400`.

A declaration keeps the contract of the type it declares, so a pattern validates a request without running anything: `ParamsPattern::validate(parts, validation)` resolves every occurrence and capture as its extractors would and builds nothing, answering the same `400` messages, every problem in occurrence order. The router captures the path and validates once a route matches and before it runs, at `ParamsValidation::Readable` (an occurrence no declaration reads, an overwritten one included) or, for a command line in a strict url space, `Strict` (an undeclared key too), so the extractor's read that follows is the read alone. A required param left out is still the extractor's to refuse, since middleware may answer first, as `--help` does. A request stored to be sent later validates at `Complete`, every required param present as well, against the pattern its route's `ActionNode::params` holds. A declaration built from data, ie an `ExchangeGroup`'s force flag, validates by its fields' schemas.

`--help` lists the same patterns, so it documents exactly what a command line may hold. Each route lists its own params and its steps' beneath it; a middleware declarer at or above the url space root is listed once, under "Inherited params", grouped by extractor; one between the root and a route (a server on a `serve` route) is listed beneath that route; a route taking `AnyParams` is marked as forwarding. The web's root help adds "Launch", every `BootstrapConfig` knob but the request rank ones (`server`, `path`, `host`, `port`, `ssh-port`, `tls`, `tls-dir`), and "Before the build", the registered prescans. A command line reads the whole entry's help shorter (`CliHelpPage`): each route and each flag on a line, where `<route> --help` has the rest. It answers whether or not the router spreads `{HelpHandler}`, since every `CliServer` declares its own (`CliHelp`) for the command line alone unless its `help` is cleared, while `?help` over http stays the router's to serve. The `beet-create-cli` skill walks through building a CLI on all of this.

A document's fields become a route's inputs only by opting in, `RequestProps` spread on the `Instance` it feeds, so no field list is copied: `<Route path="logo" {PrefabPage}><template><Instance document="design/Logo.bsx" props={mode:"auto"} {RequestProps{pin:["mode"]}}/></template></Route>`. Its declaration is the document's schema, so `--help`, a strict url space, a route form and a tool see exactly its inputs, and it reaches the route from wherever the instance sits: an instance in a document, at any depth of the documents a page renders, is folded at compile into the package record's `RequestInputs` (each document's own request instances and those of every document it renders outside a `<template>`, a dependency's read off its own record, two instances reading one param apart refusing the compile), which a `ScenePage` route reads, so no page is fetched to declare it; an instance in a `PrefabPage`'s template declares as `RouteParams` on the held template, a step of the route, with what its document renders off the record. A request resolves over the inline props, its base, as the instance activates: the occurrences in order, the defaults, then the pins, which keep their inline value and refuse a request setting them, at, beneath or above. `only` and `except` narrow the inputs, `key` names a scalar or list root (`--count=4`), or a parent segment for an object (`--logo.stem.height=0.8`), and `body` takes a typed JSON body as the whole root. A field of a named Rust type reads that type's spelling, a color's hex. A request never writes a stored value. The instance reads the request it is built for, so it sits in a page built per request, a `PrefabPage`'s template or a `ScenePage` document. A record a page edits and its url follows is a `RecordParams` instead, the scenes docs' Records: its params read as `RequestProps` reads them, its `RecordParamsPlugin` (in `RouterPlugin`) writing each edit back into the url in place, and an instance whose props bind such a record takes no `RequestProps`. A capture the scene names supplies the input of its name, `<Route path="logo/:mode" {PrefabPage}>`, a path param there rather than a flag, refused as the tree builds where the input's type cannot be read from it or the action declares the capture itself; a param a `RecordParams` writes back is always a flag.

What a caller supplies a route is one projection, `RouteInputs`: its own params less those pinned and each path capture after its static prefix, of the type the action's path param or the document's input it supplies declares, and text where nothing declares one (`RouteTree::by_prefix`), required only where a call must supply it, any other key allowed where the route takes `AnyParams`. An agent's `RouteTool` describes and forwards through it, each argument a JSON param, and `<RouteForm route="deploy"/>` generates a `DynamicForm` from it. A route form edits a draft of its own and invokes the route only on submission, navigating its surface to the route with the draft written as its params, as a link reads them (`/deploy?stage=prod`), so a side-effecting route never runs because a control moved; an instance edited live is a `DynamicForm` bound to its document instead. A route form builds in a page built per request, ie a `ScenePage` document, never a `PrefabPage` template, which expands once with its route.

A command line rebuilt from a request, like the one a refused deploy suggests running with `--elevated`, repeats only `ParamsPattern::recognised`, never the raw argv, which may hold the very typo that led there, and in the order written, so it is the same every time. Forwarding is opaque: `AnyParams::undeclared` keeps every occurrence it keeps in order, each input untouched.

## Render geometry

Rendering deliberately severs the `ChildOf` hierarchy: the document layout is built **detached** and **ephemeral** (rebuilt per request), and the route's content is spliced into the layout's `<slot>` *by reference* (a `Portal`), never reparented. So a widget living in the layout (the sidebar, the head) has no parent path back to the route, its tree, or its content. The two trees are connected only by the explicit edges below.

```text
ROUTE TREE  (persistent; RouteTree component lives on the root ancestor)
  router root ───────────────────────────────┐  [RouteTree]  ◄── cx.router()
   └─ … ─ route entity  ◄── cx.route()       │  (the matched action)
                │                            │
                │ for a FixedPage,           │
                │ content == route entity;   │
                │ for every other page,      │
                │ content is a DETACHED root │
                ▼                            │
            content entity  ◄── cx.content() │  (carries DocMeta, etc)
                ▲     ▲                       
                │     │                       
   ┌────────────┘     └────────────────┐      
   │ Portal (beet_ui)                  │ ContentRef (beet_core)
   │ slot child → content;             │ layout root → content;
   │ walker splices content in,        │ the head title binding
   │ style cascade inherits through    │ hops it to read the route's meta
   │                                   │
LAYOUT TREE  (ephemeral, detached, rebuilt per request)
  layout root  [PageRoot, ContentRef ──► content]
   ├─ head … <title>{ $entity:PageRoot/DocMeta.title }</title>   ◄── RouteHead
   └─ body
       ├─ slot child  [Portal ──► content]    (content spliced in here at render)
       └─ RouteSidebar
```

The matched `route` entity is reachable from **no** layout edge (`Portal` and `ContentRef` both point at `content`), so the per-request facts a layout widget needs are threaded explicitly through `RequestContext` rather than re-derived by traversal:

- `route` — the matched route entity, the in-tree anchor.
- `router` — the entity that owns this request's `RouteTree`; widgets read the tree off it directly (no ancestor walk).
- `content` — the rendered content entity, off which per-route components (eg `DocMeta`) are queried.
- `surface` — the surface a navigator builds the page for, `None` for a page rendered once and released (see Page routes). A layout's context has none, since middleware receives the request's parts alone.

`PageRoot` marks the entity the serializer walks, the route's own content for a plain route and the layout for a wrapped one. `DespawnAfterRender` lists the ephemerals torn down after each render; nothing is cached between requests.

`LivePage::prepare` runs the layouts, resolves each server island (below), resolves the `--root` render param (`main` or `content`, one cascade documented on `RenderRoot`, absent for the whole page) and, when the request names a `--media-ingest` policy, the media resolve step, into a `LivePage` a caller renders through any registered target (`beet_ui`'s `DocRenderers`). A request is `LivePage::respond`, one render whose media type `Accept` negotiates, so a direct caller in `LivePage::scoped` naming the same type gets exactly the body a client does, and both release the page whatever the outcome.

### Page routes

A page route answers a request with a page. Every one but `FixedPage` builds a fresh detached tree per request, released after an http render and held by a navigator's surface until it navigates away:

- `render_action` constructors build a page from a rust handler.
- `ScenePage` activates a package document's scene from its cached prefab, a transient use recorded nowhere, and `DocumentView` parses any file a request names.
- `PrefabPage` clones the route's one `<template>` child, so each surface viewing the route holds its own `<input>`, scroll offset and focus. A clone runs no `#[template]`, so per request work is a component's `on_add`, reading the request through `RequestContextStack`.
- `FixedPage` makes the route's children one live tree, shared by every request and every surface.

A page knows at its build whether it is live. The in-world navigator puts its host on each request it builds as a `LiveSurface`, a request extension no transport carries and no client can set, and the content build reads it as `RequestContext::surface`. A page owning ephemerals settles before its first render, so a hook that parked async work (`TemplatePending::park_task`) delays the answer until it lands, and a `TemplateError` anywhere in it fails the request.

### Layouts

A layout is render middleware, `Layout(Document("templates/Layout.bsx"))` declared on an ancestor of the routes it wraps (typically the router): the document is instantiated around each page. `Layout(Template("PageShell"))` names a registered rust `#[template]` instead, from rust `Layout::of::<PageShell>()`, so a rename follows the symbol.

`PageShell` is the page shell, the one document every layout builds on: the route's head (`RouteHead`, its title, meta, icons and social card), the web head chrome and the themed body, and no chrome of its own. A tool wraps its routes in it as it stands, a viewport-fixed column whose `<main>` scrolls; a site composes its header, sidebar and footer in its own layout document on `<PageShell flow=ShellFlow::Document>`, a body that grows with its content. `FrontmatterHeader`, `YouTubeEmbed`, `FolderIndex`, `RouteHead` and `RouteSidebar` are the article chrome such a document composes.

Layouts **nest**: every ancestor declaring one wraps the route exactly once, furthest ancestor outermost. So a site shell on the router and an article shell on `<Route path="blog">` render as `Layout(ArticleLayout(post))`, and the inner one is chrome only, never a second document.

```bsx
<Router {Layout(Document("templates/Layout.bsx"))}>
	<RoutesFolder src="routes" filter=GlobFilter{exclude:["blog/**"]}/>
	<Route path="blog" {Layout(Document("templates/ArticleLayout.bsx"))}>
		<RoutesFolder src="routes/blog"/>
	</Route>
</Router>
```

Each wrap adds one layout root to the chain, so `ContentRef` on an outer layout would name the layout beneath it rather than the page. It never does: the wrap resolves `ContentRef::terminal` first, so both the link and `cx.content()` name the route content however deep the nesting, and a head `<title>` binding reads the post's meta through both shells.

### Page metadata

A document's metadata is the frontmatter components it declares at its root. A markdown page writes frontmatter, a BSX page writes bare spreads on its root element, and both lower to the same root components:

```md
+++
title = "Full Stack Bevy"
created = "2025-07-11"

[RouteMeta]
slug = "full-stack-bevy"
+++
```

A component is document metadata when it reflects `Frontmatter` (`#[reflect(Component, LexiconDef, Frontmatter)]`), as `DocMeta`, `RouteMeta`, `DateRange` and `FolderMeta` do, a downstream crate's registered the same way (the frontmatter module docs, `beet_scene`), and `DocMeta` with the mark itself live in `beet_core`, so a crate with no interface reads both. They are read from the root alone: the same component on any other entity is that entity's own, ie the `DocMeta` of a `<Route>` an entry declares. A document one names, ie its author, is never loaded with it. The compiler hoists them onto the document's scene record and copies every document's metadata onto its entry in the package's folder records (`SceneRef::meta`), routed or not, so anything listing a package's documents, a router's pages or a file explorer, reads each title, date and order with the package's tree and fetches no scene. Unsectioned keys declare the registry's metadata type (`DocMeta`, `DocParsers::metadata_type`), except a key spelled as a type, which declares that component from its literal (`DateRange = "2016/.."`); a `[Section]` header names its component by short type path, and one this binary does not register is left off.

### A folder of pages

`<RoutesFolder src="routes"/>` serves one page per document under a folder of the package, one lister of the package record's metadata among any number. As it lands it takes the documents of the package linked above it under `src` passing its `filter` (the package's entry never a page), applies the url rules and spawns one `ScenePage` route per page, its metadata inserted, so the route tree, the sidebar, the sitemap and the feeds know every page without fetching one, and a page's body is fetched with its load set on its first request. The url rules: the extension dropped, a trailing `index` collapsed to its folder, a `slug` renaming the last segment (an index declaring one gets no route and is raised by name, its siblings serving), and a leading `<number>-` setting the `RouteMeta` order while staying in the url. With `unlisted=true` every page it serves is unlisted, ie a folder of work rather than of posts, so no document repeats it.

A content reload compiles the package again and links it, which spawns every folder's routes again: the new routes spawn hidden, the old ones retire, and a request in flight keeps its route until it answers.

`DocMeta`, `RouteMeta`, `DateRange`, `FolderMeta` and `FrontmatterBody` are the metadata beet ships. `DocMeta` is the document's own, `draft` among it, and `FrontmatterBody` names which of it the body opens with, `<FrontmatterHeader/>` rendering its `title`, byline (whom it credits and `created`), `description`, `video_url` and `image_url` so a page never repeats them by hand, declared by a page or on its route for every page beneath it, never a folder's index, or named by a layout for what neither reaches, an index among it, `<FrontmatterHeader body=FrontmatterBody{title: true}/>`. Its `created` and `updated` are a `PrecisionDate`, written at the precision the author knows, `"2016"`, `"2016-03"`, `"2016-03-14"` or an RFC 3339 datetime, and kept at it: a byline and a sitemap read it as written, `2016` or `March 2016`, while a feed and a standard site document read the instant its unit begins. `RouteMeta` is the route's: the router reads `slug` for the url, `order`/`sidebar_label`/`expanded` for the nav, and `visibility` for the nav and the listings. `DateRange` is a span, `start` through the end of its `end`'s unit, ongoing without one, written as a `[DateRange]` table or an EDTF interval (`"2016-03/2018-11"`, `"2016/.."`). `FolderMeta` is a folder's, declared by its index document: `threaded_announce` asks that its items' announcements reply to the index's.

`authors` names whom a page credits by the paths of their documents (`authors = ["actors/ada.md"]`), each declaring the `Actor` it describes, its title their name and an `[AtprotoIdentity]` their account where they have one. The name is read off the package record wherever it shows, the header, a folder index, the head's tags, a social card, the feed, the search index and a standard site document's contributors (`ActorQuery`, `Credits`), so renaming one document renames them everywhere, no page fetches it, and a page naming a document the package has not fails to compile. Someone with no document is credited by name alone in `byline`, as a Word file credits its creator.

An actor's document serves as a page like any other, its layout placing `<ActorProfile/>`, their picture, name and handle, and `<ActorDocuments/>`, every page crediting them. An agent's document is its definition, so its page shows it as written and builds none of it.

`visibility` says who a page is for: `Public` serves and is listed everywhere, `Unlisted` serves to whoever holds the link and appears in no index, sidebar or `<FolderIndex/>` in production (and is marked `noindex` for crawlers). `draft = true` says its document is unfinished, routed or not: production leaves it out of every listing and answers `404` for it, exactly as for an unknown url, while every other process shows it in the nav. Its file goes with it: a release holds neither the source, the scene nor the patches of a draft, and the `{ServePackage}` mount of a production launch from sources answers none of them, though the folders listing what it compiled keep its name and title. An image a draft shows is a file of its own, and a repository which is itself public still shows the lot. So nothing released may name a draft: a release refuses a finished document made with one, and a page naming another package's draft is refused as it compiles. A package whose readers are its writers, ie a board, serves and lists its drafts in production by asking in its entry, `<DraftPolicy in_production=true/>`, and even there no sitemap, feed, search index or publication names one. `PageFilter` is the one rule the nav, the listings and dispatch read.

### Listing folders

`<FolderIndex/>` lists documents in folders of the package, read off the package's tree like a `RoutesFolder`, never the route tree, so a folder no route serves lists all the same. Its `folders` and `pin` name package paths (`routes/blog`, `routes/blog/1-full-stack-bevy.md`), its own folder where `folders` names none, and a name holding no document is an error `beet check` reports. A folder lists the documents directly in it declaring a `DocMeta` and each index of a folder directly in it, never its own index. Pins come first as written, then the folders' documents interspersed by `sort`, a `SortOrder` literal (`sort="created desc"`) over the frontmatter mirror (`FrontmatterMirror`): `DocMeta`'s keys flat, every other component under its type name (`DateRange.end desc`), plus `path` and `order`, several fields joined by `+` sorting by their sum (`Approach.fit + Approach.access desc`). A type the package declares by a schema alone (`<DynamicComponent/>`) reads as any other. Ties fall to the default, `order, created, path`, and a value an entry lacks sorts last. A document listed twice appears once at its first place unless `allow_duplicates`, and `limit` caps the list, pins included. An entry links to the page a route serves it at (`DocumentPages`), else to its `link_url`, `video_url` or `image_url`, and is numbered `#N` by its place in its own folder under the default sort, so a blog listed newest first keeps post `#1`.

`filter` keeps the folders' documents matching an `EntryFilter` literal over the same fields (`filter="fit >= 2, sector = Aged care | Health, !approached"`). `narrow` hands the rest to the reader: a search over the entries' words and a select of each named field's values (`narrow=["Organization.sector"]`), a `NarrowList` with every entry already on the page, so nothing is asked of a server and the list reads whole without scripts. What a reader asks for stays in the page's address. `beside` names documents read with each folder's index (`beside=["approach.md"]`), so a thing kept as a folder of documents lists as one, ranked and narrowed by the frontmatter of them all.

With `item="templates/Card.bsx"` each entry renders as an instance of that document, a card the author writes. The entry's frontmatter components land on the instance, so the card reads them by type through the reserved `$entity:Instance/` place as a page reads its own (`$entity:Instance/DocMeta.title`, `$entity:Instance/DateRange.end`), a component the entry lacks reading as nothing. Beside them the listing computes a `FolderEntry`: `href`, `number` (the `#N`), `credited` (the names it credits) and `thumbnail`, falling back from the document's own image to its YouTube video's poster, then to its page's social card, so a card reads one field. `site/templates/Card.bsx` is the site's own.

### Runtime routes

No route is implicit, the runtime's own included: a router serves what its entry names. `{Status}` answers the runtime's state at `/status` as the request accepts, a page for a person and json for a probe (the health check every deploy block points at); `{AnalyticsBeacon}` takes the posts of a page's beacon script at `/analytics` (beet.org's is its `scripts/analytics.js`); `<ClientIoRoute/>` is the `/__client_io` channel a page or a runtime joins to hear the server's store change under `--watch`, declared under `bx:cfg="feature:client_io"` where a binary may lack it; `PageShell` renders the page's half (`ClientIoScript`) wherever the route and a watched store both exist. The channel carries typed events both ways, those registered with `ClientIoEvent`: a client's triggers on the entity of its own socket, which holds the request it opened with (`ClientIoClient`), so a reply goes to that client alone, and a page of another origin is refused. A route that acts as the operator requires `OperatorOnly`, which refuses everyone else: the command line and the repl are the operator's, and a browser is once it signs in through the `OperatorLogin` on the router above, by a one-time link `<Route path="operator/link" {OperatorLink}/>` prints, `<OperatorSignIn/>` takes at a path of its own and `<Route path="operator/sign-out" {OperatorSignOut}/>` undoes. `{ServePackage}` publishes the package at `/package`, the store a page's tab boots through: a source launch's directory with the compiled form beside it, or, for a runtime booted from records, the repo they were read from (`PackageRepo`), whose release the tab then boots by record, pinned, compiling nothing. `<ServeRuntimes/>` serves the runtimes the package declares (`<Runtime name platform features/>` under its `<Package>`), and the one its entry runs on from a dependency, at `/runtime/<name>/<platform>/`, where each is built, read from the package's records and refused where the bytes no longer hash to the cid the record names, and their manifest at `/runtime`; a page's `<Wasm/>` boots the entry's browser runtime where the page's `BootPolicy` asks for one (the beet-cli README's Browser binaries); `<ServiceWorker runtime="beet-sw" package="/package" entry="main.bsx"/>` declares the origin's service worker, whose script it serves beside its runtime at `/runtime/beet-sw/browser/worker.js`, the entry again with no DOM answering a page load from the browser's own store, and a page registers it with `<ServiceWorkerScript/>` in its head (the beet-cli README's Browser binaries). The worker drives a `FetchWorld`, the entry's world built once and answered a request at a time, which the Cloudflare Worker entry drives too, standing another where a request holds one long (`FetchSlot::with_worlds`), since a service it waits on may ask this Worker something before it answers, and answers only what `FetchWorld::serves`: a read of a page. `<ServeHandles/>` hosts each account's home package at `/@<handle>`, a route at `@:handle/*path?` that the host's static routes at the same level answer before: the handle resolved to its public repo, the package its home record names loaded anonymously from its `latest` release, pinned to the cid read, onto a root of its own whose router answers the request with the handle stripped, so the host's routes, store and cascade never reach it, and the url attributes its pages render are rooted under the handle (`UrlMount`), a boot script's urls not among them. A handle's package loads once however many first requests arrive together, and its `latest` is read again after `HostedHandles::with_refresh` (a minute), a newer release replacing the old. `Router::with_defaults()` is the router with its request logger, help and navigation middleware, and no routes.

### The scripts of a page

A beet script is sandboxed and runs wherever beet does: `bx:run` and `bx:event`, whose program reaches what its `ScriptConfig` grants and nothing else. A script file is the exception, for the browser alone. It runs in the page itself with all the page's access, so it is part of its package like any other file.

Every page a router answers says so in its `Content-Security-Policy`, with nothing to declare:

```text
script-src 'self' 'wasm-unsafe-eval' 'sha256-..'; object-src 'none'; base-uri 'self'
```

| What a page holds | Runs |
| --- | --- |
| `<script bx:run>`, `bx:event:click` | always, in its sandbox |
| `<script src="/scripts/tree.js">`, a file of the page's own origin | in the page |
| `<script src="https://example.org/tree.js">`, a file of another site | in the page, where its document writes the address itself and the router declares the site, `<Router {AllowedHosts{hosts:["example.org"]}}>`, else the package does not compile |
| an inline script beet wrote (`VouchedScript`), ie the loader of a runtime | in the page, by its digest |
| any other inline script, an `on*` attribute, a `javascript:` address, `eval` | never |

A document holding one of the last row doesn't compile, the refusal naming what to write instead. What a record or a script adds to a page already standing is left out of it with a warning.

A handler answering html of its own vouches for its script with `VouchedScripts`, a policy it sets itself is held beside the rule, and an svg opened as a page is held to the same. Every answer carries `x-content-type-options: nosniff`, so a file of another type is never run as a script.

`AllowedHostsPolicy` beside those hosts, `{(AllowedHostsPolicy, AllowedHosts{hosts:["example.org"]})}`, also bounds where its pages' pictures, frames and requests go, each page to the hosts its own documents need. Those hosts are no place a script may come from.

### A shell

`<Route path="shell"><Shell/></Route>` gives the runtime a shell, which none has unless its entry says so: routes to open, list, read, write, resize and end a program on a pseudoterminal, `$SHELL` unless `command` names another, run on the machine or in the `<Environment>` it is declared beneath. Each opened is a `PtySession` (`beet_net`'s `pty` module docs), living on with nobody reading it and answering its owner alone. It outlives the runtime as well, held by one of its own that every runtime of that person shares (`beet_ui`'s `pty_holder` module docs): `held="runtime"` keeps it in this one instead, and `held="service"` leaves the holder to a unit of the machine's. `open="role:admin"` says who may open one in a collection grant's words. With nobody named it is the process's own person, and nobody at all where the process serves anyone else (`SoleUser`), so `--server=http` never puts a shell on the network by itself. The routes and what each refuses are `Shell`'s docs. `<PtyView bx:token:height=ViewportHeight(100) {View{subject:$prop:key}}/>` shows one on a page, on any surface its owner is at, and `<Shell page="/terminal"/>` sends whoever opens one to `/terminal/<key>` (`beet_ui`'s `pty_view` module docs). A runtime has both with the `shell` feature. Its programs run natively only, since a pseudoterminal is one's own machine's.

The same page in a browser holds a replica of each of its user's sessions, over websockets to the server at `shell/attach`, one for each thing it asks, so a tab closed or cut off ends nothing and any other browser takes the program up as it stands. Each is there only under a declared `<Shell/>`, refuses another site's page before it opens, and asks who is calling before it says anything: an account proves itself by a token its PDS signs for this one method, never in the url, and proves itself again for as long as the socket is open. `open="this-machine"` admits whoever browses from the machine itself, which has to be written, because another person of that machine or a proxy running on it would pass for its owner. Several tabs may show one program, each scrolling and selecting on its own, and only the one holding the lease types. An account that loses its standing is cut off within ten seconds of the server knowing, which a group's host tells it at once or it reads within `SpaceMembers::BOUND`, five minutes, and one signed out everywhere within that as well. A server, PDS or group's host out of reach ends nothing: the tab says it is cut off and dials again.

### A workspace

A workspace is one page showing others side by side, each in a pane its user arranges by keys and finds again on the next launch (`packages/workspace`, depended on by path or release). A runtime decides what it opens by what it mounts: every page a user browses to, and every route marked `PaneOpener`, one that starts something and answers a redirect to the page showing it. An opener that is `visibility:Unlisted` is left off the menu, for a page listing many to offer with an `OpenPaneControl` of its own, `in_place` having the pane of that page go to it, and back. A kind of thing joins it with two routes and nothing registered:

```bsx
<Route path="clock" {(StartClock, HttpMethod::Post, PaneOpener, RouteMeta{sidebar_label:"Clock"})}/>
<Route path="clock/:key" {ScenePage{document:"Clock.bsx"}}/>
```

A pane is on a route, `{PanePage}` showing the page its history is on, that page built within this one for the same surface and caller, so it answers a pane as it answers a navigator. A link in the page is the pane's to follow, joining the history its record keeps. Where each pane sits is a record of the `org.beet.ui.pane` collection, which the entry declares. The routes, the records and the document are the `workspace` module's docs.

### Server islands

A server island is a named region of a page whose content renders live, so a page the edge holds for a week still shows a count or a thread from the last minute. The island contains its content, held unbuilt, and a `slot="fallback"` child shown until it arrives:

```bsx
<ServerIsland name="comments" {CacheHeaders{edge_max_age: "60s"}}>
	<StandardSiteComments/>
	<StandardSiteReplyLink slot="fallback"/>
</ServerIsland>
```

From rust both are closures, `<ServerIsland name="visits" content={|| rsx!{ <VisitCount/> }}/>`.

It is never a route of its own. Its address is its page's path under a reserved prefix, then its name: `/_server-islands/blog/ecs-router/comments`, the home page's `/_server-islands/visits`. One `<ServerIslands/>` at the router root, beside `<Sitemap/>`, answers every island: it builds the addressed page as its own route does and renders the island alone. A glob with no `PageRoute`, so no listing ever walks it.

One declaration, four renders, chosen by the caller of `LivePage::prepare` and never by a param:

- **Placeholder.** The http page handler's html: a `<beet-island name="<name>">` custom element around the fallback (so it sits inside a paragraph as well as a block) carrying the island's [fixi](https://github.com/bigskysoftware/fixi) attributes, and the page ending with the island script once. fixi fetches the island with `Accept: text/html` as it binds the placeholder, and the swap lands only when the response's `beet-island` header names it. The content never builds, so nothing live is cached with the page. A page carrying an island under a router with no `<ServerIslands/>` fails here.
- **Island.** The island route's answer: the island built inside its page's request context, so a widget in it reads the page as a layout widget does, its async content awaited, led by a `<style>` of the rules its own subtree selects so a swap is styled on a process that never built it. Content any part of which failed to build (a `TemplateError`, a failed read included) answers an error, so the placeholder keeps its fallback rather than swapping in an empty island.
- **Inline.** Every other render, a live surface, a scoped render or any non-html response, builds every island in place like any other content.
- **Fallback.** A render whose request carries the `IslandFallbacks` extension, which no transport can carry: each island's fallback built in place and its content never, so an offline render (`beet render --island-fallbacks`) reads no live source.

The island route's response carries the island's own `CacheHeaders`, `no-store` when it has none, never the page's or the router's. Island content carrying a `<script>`, which a swap leaves inert, two islands sharing a name on one page, and an island nested in another are errors.

In a browser fixi owns every island request and swap. It is vendored unchanged (`IslandScript`, its version, source and digest), served by every router from the page's own origin and named with its integrity, beside a small adapter holding beet's policy for its own controls alone: a request is same origin and carries the body beet chooses, never an enclosing form's fields; a response swaps only when it succeeded, is html and names the island it lands in; anything else keeps what the island shows and says why on the console. A booted tab adopts a served placeholder whole, whatever fixi swapped in, and a placeholder it paints fresh is bound by fixi as it lands, installing the script first on a page that carried none, so nothing in the world fetches an island and the service worker answers none.

An island's browser options are attributes, each an `fx-*` attribute of one managed control (`IslandControl`, the only code spelling them), ignored by every inline render:

| Option | Default | Meaning |
| --- | --- | --- |
| `action` | the island's address | the address requested |
| `method` | `IslandMethod::Get` | `Get` or `Post` |
| `trigger` | `fx:inited`, as fixi binds it | one DOM event name |
| `target` | the island itself | a selector for the island the answer lands in |
| `swap` | `IslandSwap::InnerHtml` | `InnerHtml`, `AfterBegin`, `BeforeEnd` or `None`, never one escaping the island |
| `ignore` | off | leave it unbound, so only another control fills it |
| `transition` | off | swap inside a view transition |

A page load is one DOM event, `beet:page-load` (`IslandControl::PAGE_LOAD`): the island script dispatches it once as a served document loads, and a booted tab once per in-world navigation it commits, never for its adoption of the served page, a repaint, a move through history or a reload, each relayed to every control it triggers with a token of its own.

Async island content parks on its build root with `TemplatePending::park_task`, never `Loading`, and its failure rides `TemplateError`: `<VisitCount/>` is the worked example, `<StandardSiteComments/>` (an article's comments, the replies to its announcement read from the Bluesky AppView with the `atproto` feature) the second, its fallback the `<StandardSiteReplyLink/>` reading the same index synchronously.

### The visit count

A site's visit count is its recorded page loads, a refresh among them: a public hit counter anyone advances by loading a page again, neither a count of people nor analytics' sessions, which it never reads. The count is the `count` counter field of the package's `org.beet.visits` record `self`, granted `increment` to anyone, so it lives in the package's tables and outlives every deploy:

```bsx
<!-- the entry, beside the package's table store -->
<Collection name="org.beet.visits" owner="package" key="literal:self" read="anyone">
	<CounterField name="count" increment="anyone"/>
</Collection>
<!-- the router root, beside <ServerIslands/> -->
<ServeRecords/>
<!-- the layout, once, so every page records -->
<VisitRecorder/>
<!-- a page showing the count -->
<ServerIsland name="visits" ignore>
	<p><VisitCount/> and counting</p>
	<p slot="fallback">Every visit counts.</p>
</ServerIsland>
```

`<VisitRecorder/>` is a hidden managed control sending the verb `increment count by 1` to the record on each page load, `POST /xrpc/org.beet.records.changeRecord?collection=org.beet.visits&rkey=self`, a page that boots no runtime having no other way to reach it, with a token its page made for that load alone. `<ServeRecords/>` is the package's records route, the single writer of its records (`beet_net`'s README, "Grants and the single writer"): it checks the verb against the grants and applies it under a receipt keyed by the token, kept for the current and previous UTC day, so a retried request for one load counts once and a new load counts again, then answers the page's `visits` island rendered with exactly the record it committed (`CommittedRecord`, carried in the request's extensions), or the record as json on a page without one. A set of the count, or an increment by more than one, is refused naming the grant. Every answer is `no-store` while the page around it stays cacheable, and the island's `ignore` means no read of its own races the write. A request another site's page sent is refused (`SameOrigin`). A live terminal records each page it opens or navigates to by the same request in world, and nothing else records: rendering a page, its island or a preview never writes. Elsewhere `<VisitCount/>` reads the count live, zero before the first load, its failure an error never shown as zero.

## Syndication

`<Sitemap/>`, `<Robots/>`, `<RssFeed/>` and `<SearchIndex/>` are the machine-readable faces of a site: opt-in tags spawning ordinary static `GET` routes (`sitemap.xml`, `robots.txt`, `rss.xml`, `search-index.json`) that walk the `RouteTree` and serialize it, so they serve as any route does with no special casing.

Position is the whole configuration surface. A `Router` is a url space and routes root at their ancestors, so `<Sitemap/>` under the router root covers the site while `<RssFeed/>` inside `<Route path="blog">` serves at `/blog/rss.xml` and feeds only the posts beneath it. The feed and the index carry each page's real body, its `--root=content` render (html for the feed, plain text for the index), so neither carries the chrome a layout adds.

They need an origin to resolve their absolute urls against, so a `RuntimeConfig` with no `homepage` fails their dispatch naming the field.

The same listed pages are the source of a site's [standard.site](https://standard.site) records, built with `dag_cbor`: a folder whose index declares a `StandardSitePub` in its frontmatter is a publication, found by the site's one `<StandardSite/>`, and `StandardSitePublication::from_declaration` turns it into the `site.standard.publication` record, named and described by the index, and `StandardSiteDocument::render` turns a page's metadata and its live page into its `site.standard.document`, the post as plain text and as a member of the lexicon def its publication's `content` names, by default `org.beet.scene#body`, the post itself as a beet scene with its images by url, rendered through `beet_ui`'s `LexiconRenderers`, the cover and any blob a format references uploaded off the same tree. The optional formats, Leaflet's `pub.leaflet.content` today, written and read back through `LexiconParsers`, are the `standard_site_extra` feature, never a publication's default and in no deployed binary. With `atproto`, the publish sequence converges each publication's public repo to them, one named post at a time, then announces each on Bluesky and rewrites the committed index the served site reads: `site/main.bsx`'s `social/publish` and `social/probe` are the worked example. A lexicon value is rendered and parsed by NSID through `beet_ui`'s lexicon registries, `LexiconRenderers` and `LexiconParsers`, which sit beside the media type ones and are documented in `crates/beet_ui/src/lexicon/mod.rs`. Each record type is exactly its lexicon; the cheatsheet is the module docs of `src/router/site/syndication/standard_site/`.

[`Action`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Action.html
[`beet_ui`]: https://docs.rs/beet_ui
