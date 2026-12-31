# Beetmania

A fan site for beets, declared entirely in markup and deployed at [beetmania.beet.org](https://beetmania.beet.org): recipes, growing guides, a beet counter, advice on how not to eat too many, and a blog published to Bluesky. `main.bsx` is the entrypoint, `routes/` is the content, `templates/` holds the site's own BSX templates. No Rust authoring, no codegen, and no `main.rs`: the `beet` binary discovers `main.bsx`, and the `CallOnReady` verb it declares runs the command it is asked for the moment the entry loads. One of those commands is `serve`, the site itself; the others deploy it and publish its blog.

```sh
# run from the site dir so the binary discovers its main.bsx (or pass --entry=<path>)
cd examples/beetmania

# HTTP server
beet serve --server=http

# live terminal
beet serve --server=tui

# every command the entry declares
beet --help

# lint every page (a dev command, run from the workspace root)
beet check examples/beetmania

# the browser boots the same entry from the served page (see Layout.bsx),
# on the browser runtime this builds into runtime/beet-ui/browser (run from the workspace root)
just build-wasm-ui
```

Because the site is runtime files, edits to `main.bsx`, the templates, and the routes need no rebuild, just rerun (or re-request, in HTTP mode). The [first tutorial](https://beet.org/docs/tutorials/guestbook-scenes) installs the CLI, whose default features serve it.

## Layout

```
beetmania/
  main.bsx       the entrypoint: the commands, the served router and its middleware
  templates/     the documents others are built from, eg Layout.bsx and widgets/Card.bsx
  routes/        the content: every file is a page, eg recipes/borscht.md
  assets/        the beetroot logo, plus what the `assets` command borrows and derives
  derived/       the blog's standard.site index, written by `social/publish`
```

There is no `main.rs`. The `beet` binary discovers `main.bsx`, roots the package store at this directory, compiles it as a package (its pages among its documents), and activates `main.bsx` as the entry root. The root `<CliServer>` then dispatches the command line into its router: `serve` boots the servers, `--server=http` the HTTP listener, `--server=tui` the live terminal, `--server=dom` the page in a browser tab.

## The served site

The site is the router under the `serve` command:

```html
<Route path="serve" {(HttpServer, TuiServer, SshTuiServer, DomServer)}>
	<Router {(RequestLogger, CacheHeadersMiddleware, CacheHeaders, HelpHandler, NavigateHandler, Layout(Document("templates/Layout.bsx")))}>
		<Instance document="templates/Styles.bsx"/>
		<RoutesFolder src="routes"/>
		<Route path="package" {ServePackage}/>
		<ServeRuntimes cache="1h"/>
	</Router>
</Route>
```

- The servers own the route: `HttpServer`, `TuiServer`, `SshTuiServer` and `DomServer` are transport components, and `--server` selects which boot, so the same markup serves every target with no host binary. A server a binary cannot boot (`SshTuiServer` in a lean build, `HttpServer` in the browser) boots nothing there and the entry keeps its shape.
- `<Router>` is the `beet_router` dispatch component, the servers' child, and a url space of its own: its pages are rooted at `/` however deep the command, and no request reaches a sibling command.
- `{ServePackage}` publishes the site's own folder read-only at `/package`, the store the browser process reads this entry through; `<ServeRuntimes>` serves the runtime the `<Package>` declares at `/runtime`, the page's `beet-ui`, built into `runtime/beet-ui/browser/`, and `beet-thin`, the script that serves a page needing no world. The frame a page's event scripts run in is the router's own to answer.
- `<RuntimeConfig/>`, beside the commands, is a resource declaration: a capitalized tag naming a `#[reflect(Resource)]` type patches the live resource's named fields (here the site title, description and homepage), leaving the rest, eg the version, which is the package record's, untouched. It produces no markup.
- The `{(..)}` spread stacks middleware components onto the router entity, exactly as a Rust `world.spawn((Router, RequestLogger, ..))` would: request logging, the cache policy (html held by the Worker's cache, which every deploy and `sync` starts empty), `--help`, terminal link navigation, and the layout.
- `<Instance document="templates/Styles.bsx"/>` builds another document in place, named by its path: the site's style rules.
- `Layout(Document("templates/Layout.bsx"))` is render middleware: every page's body transcludes into the default `<slot/>` of that document, instantiated around it per request. Declared on a child route instead, it nests inside its ancestors', which is how the blog wears `templates/ArticleLayout.bsx`.
- `<RoutesFolder src="routes"/>` serves one route per page under its folder (`.md`/`.bsx`/`.html`), each page activated per request from its compiled scene. `index.*` collapses to its folder, and every page's frontmatter rides the package record so navigation knows every page's title and order without fetching one.

`templates/Layout.bsx` composes registered widgets (`<RouteHead>`, `<Header>`, `<RouteSidebar/>`, `<Stylesheet/>`) with plain markup. A page instantiates another document by its path, eg `<Instance document="templates/widgets/Card" props={title:"Today"}>`, its children filling that document's `<slot/>` (see `routes/counter.bsx`).

## The cook-off

`routes/contest/` is a cooking contest kept as a [project](../../crates/beet_project/README.md): each piece of its work is a document, an entry, the judging, the prize, a question somebody has to answer, holding who has it and what it waits on. `<IssueBoard folder="routes/contest"/>` in `templates/ContestLayout.bsx` shows the work beneath each as cards in columns. Nobody moves a card, where a piece stands being worked out from the documents, so changing one is an edit to its file:

- `routes/contest/tinned-beets.md` waits on Beetmania's answer. Write it beneath an `## Answer` heading with `outcome = "completed"`, and its card moves to Done.
- `routes/contest/entries/index.md` is to be checked, every entry beneath it being in. End it too and the judging, which waits on both, begins.

The cooks and the judge are documents in `actors/`, beside the site's own two. `routes/contest/next-year.md` is a draft, so the published site leaves it out. The whole folder is `unlisted` where `main.bsx` serves it, so a piece of work is never announced as a post is.

## Bindings

All interpolation is reactive and prefixed with `$` and its source (the canonical grammar reference is the `beet_scene::formats::bsx` module doc). The site uses two of the sources:

- `$record:` document state: the beet counter binds `{$record:count=0}` and the buttons mutate it from a one-line event script, `bx:event:click="target.with_field('count', count => count + 1)"`.
- `$prop:` document props: `Card.bsx` declares a `title` field (`<StringField name="title" required/>`) and binds its heading to `{$prop:title}`, filled by the instance's `props={title:"Today"}` and checked against the field at compile.

HTML responses render with the bindings settled, while live targets (the terminal today) keep syncing them continuously.

The same site renders on the web (a full HTML document), in the terminal (charcell with the same style rules), all through the standard router pipeline.

## One counter, three targets

`routes/counter.bsx` is a single no-code page that runs on every target, unchanged:

- **Window (in-process):** `beet serve --server=window` draws the same page in pixels in a window of its own, by a binary built with the `window` feature.
- **Terminal (in-process):** `beet serve --server=tui` drives the same `$record:count` and event scripts natively through the document sync, the count repainting in charcell on each click.
- **Web (the thin runtime):** `beet serve --server=http` serves the page as its first paint, its bindings listed beside it with the script of each click. The thin runtime the `<Package>` ships (`<Runtime name="beet-thin" platform="thin-web"/>`), a few kilobytes of JavaScript, runs a click's `bx:event:click` script in a sandboxed frame, stores the count in the browser's own IndexedDB and shows it in place, with no wasm and no network round-trip.

A page asking for more than a value to show and a field to write boots the browser runtime: the `<Wasm route="serve"/>` in `templates/Layout.bsx` boots the wasm `beet` binary on this same entry, read through `/package`, dispatching `serve` under `--server=dom` and opening at the page's own url. The tab then runs the page's world, reading the count the thin runtime stored.

There is no framework tier between SSR and the world: with scripts off the page is plain HTML and CSS, and above the thin runtime the browser is one more beet runtime, launched by the page.

## Icons and link previews

`<IconSet src="assets/logo/logo.svg"/>` derives every icon size a browser or a PWA asks for from the one source, and `<SocialCards/>` draws a link preview for every page the sitemap lists. Both are derived files, regenerated only when what they were computed from changes, and `beet check` warns of a missing or stale one, which the next derive writes. The beet logo is the only asset this folder keeps (the harvest post's cover is its largest derived icon); `just beetmania assets` borrows the card font from the workspace's `assets/` (hydrated with `just beet-shared pull`) and derives the rest, and a deploy does the same into the copy it publishes.

## The blog, published

The site is also a [standard.site](https://standard.site) publication on the `beetmania.beet.org` atproto account: its homepage's `[StandardSitePub]` frontmatter declares it, and the `social/publish` command writes one document per dated post, each post of the blog, the Beetmania Almanac, to the account's public repo, each carrying the post itself as a beet scene, then announces it on Bluesky, where `beetlover.beet.org` reposts and replies. The replies to an announcement are the post's comments, read live in `templates/ArticleLayout.bsx`. Its posts are made up, so the example is where a change to that pipeline is tried before it reaches a real blog; `main.bsx` documents the commands.

## The identity fixtures borrow

Fixtures, doctests and examples elsewhere in beet never name beet's own identity, so a rebrand greps clean, and borrow this one: title `Beetmania`, description `Recipes, growing guides and gentle warnings for people who love beets`, homepage `https://beetmania.beet.org`, accounts `beetmania.beet.org` and `beetlover.beet.org` (below).

## Test accounts

Two Bluesky accounts exist for this example, both made-up characters, each described by a document in `actors/`, which holds its handle and did. `main.bsx` signs in as both, the pages credit them and `/actors/beetlover` shows one:

| account | plays | handle | signed up as | did |
| --- | --- | --- | --- | --- |
| Beetmania | a test org: publishes the standard.site documents and announces each post | `beetmania.beet.org` | `test-beetmania.bsky.social` | `did:plc:7bxw2ljdoqcny4rio7oiqsru` |
| Beet Lover | a test user: reposts the announcements it is credited on and replies, the comments under each post | `beetlover.beet.org` | `test-beetlover.bsky.social` | `did:plc:xfhml5eyathkdgloyiresv4d` |

Each `beet.org` handle is a `_atproto` TXT record the `social` stack publishes (`just beetmania social deploy --stage=prod`), claimed once in the account's settings (Handle, "I have my own domain"); `just beetmania social probe --stage=prod` checks both. Their atproto OAuth sessions are `BEETMANIA_BEET_ORG_OAUTH` and `BEETLOVER_BEET_ORG_OAUTH`, kept in this machine's per-user store (`session_store="User"` on each `<AtprotoAccount/>`, one age file per secret under `~/.local/share/beet/secrets/`, sealed to your own identity), never in a checkout: a refresh token is single use, so a committed copy would dirty every commit and each worktree's copy would be spent by another's refresh. Each machine signs each account in once with `just beetmania atproto/login <handle>`, through the confidential client this site serves at `https://beetmania.beet.org/oauth/client-metadata.json`, its key `BEETMANIA_CLIENT_KEY` in the `agents` group of this example's own `secrets.toml` (see [The secrets](#the-secrets)) and its public half the committed `atproto/client-keys.json` (`just beetmania atproto/client-key beetmania.beet.org` mints both, once). A confidential client's session lasts as long as it is refreshed within 180 days, and every refresh writes the rotated session back to the per-user store under its lock, so a publish from any worktree never signs in again. The live tests read the publisher's session from the same store: there is exactly one copy per machine.

Beetmania is also beet's live test account: `just test-atproto-live` writes to it, only records it deletes again under its own collection and an `https://example.com` publication, so this site's publication is never touched.

## The deploy

`main.bsx` declares its own infrastructure: a Cloudflare Worker serving this folder's release out of an R2 bucket at `beetmania.beet.org`, and the atproto handle records for its two accounts. Both publish only from the production stage, so the example deploys as `--stage=prod`:

```sh
just beetmania deploy --stage=prod
just beetmania social deploy --stage=prod
```

The deploy machinery sits behind `bx:cfg`, so a lean binary loads the same entry, serves the site and leaves the deploy commands out.

A first deploy, or one after the declarations change what a deploy credential needs, runs elevated (`just beetmania deploy --stage=prod --elevated`), which asks the operator for the phone code and the Cloudflare mint token's roll and converges `beetmania-deploy` at both providers, lowered from this entry's stacks alone. `just beetmania audit --stage=prod` then checks the `beet.org` zone holds exactly what this entry declares under its own names.

## The secrets

A package owns its secrets document: this example's is `secrets.toml` beside `main.bsx`, which the entry's `<Secrets/>` loads and its `secrets` verbs address (`just beetmania secrets/check`, `secrets/ls`, `secrets/set`). Its `default` group holds `TF_STATE_PASSPHRASE`, the encryption of both stacks' state, and the deploy credentials an elevated deploy seals; its `agents` group the atproto OAuth client key (the sessions live outside every checkout, see [Test accounts](#test-accounts)). A secrets document holding a deploy credential belongs to exactly one entry, so nothing the example holds reaches the site's resources, and a launch of another entry against this document is refused.
