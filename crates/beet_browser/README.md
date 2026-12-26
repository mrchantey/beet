# beet_browser

Beet as a browser extension: a person's own browser, already signed in, worked from inside by the same `Page` and `Browser` (`beet_net`'s `page` module) a WebDriver drives from outside. One extension runs in Firefox and in Chromium.

An extension is a package like any other. Its entry declares the browser runtime it carries and what the browser is told of it:

```html
<Package name="garden" version="0.1.0">
	<Runtime name="garden-extension" platform="browser" features=["web_extension"]/>
</Package>
<BrowserExtension title="Garden" gecko_id="garden@example.org" sites=["https://www.example.org/*"]/>
<IndexedDbStore db_name="garden" {(JsonTableStore, SharedSiteTableStore)}/>
<ExtensionBrowser/>
<Router {Layout(Template("PageShell"))}>
	<Route path="" {PrefabPage}><template><SiteList take_back_route="sites/take-back"/></template></Route>
	<Route path="sites/take-back" {TakeBackSite}/>
</Router>
```

```sh
beet build-extension garden --out=target/garden-extension
```

The folder is what a browser loads and a store takes, with nothing fetched after: the package's release, its runtime, the scripts and one manifest for both browsers. What a package imports goes with it, from a path, since the extension's policy reaches nothing but itself.

```mermaid
flowchart TD
	entry[the entry] --> build[beet build-extension]
	functions["the PageFunctions its plugins declare"] --> build
	build --> folder["the extension's folder"]
	folder --> background["the background, a running world"]
	background -->|executeScript| page["page.js, in a shared page"]
	background -->|"the pages of its router"| panel["panel.js, beside the user's page"]
```

## Sharing a site

An extension is installed holding no site. The entry names the ones its user may share (`sites`), the only ones a browser will ever let it have, and `<SiteList/>` offers each in the panel. A click there brings up the browser's own prompt, and the `{TakeBackSite}` route it is given (`take_back_route`) gives one up again.

- **The browser holds which are shared.** `SharedSites` reads them as the world starts and at each change, so one missed while the extension was stopped is not needed.
- **A `Page` is of one site.** A tab that leaves for another is closed to it, even where that one is shared too, and one taken back is closed at once.
- **What is read of a site is kept apart** (`SharedSites::with_tables`), in the package's `SharedSiteTableStore`, and removed whole as the site is taken back. They are the browser's, whoever signs in.

A browser stops an extension's background after half a minute with nothing to do, and starts it again as a site is shared or taken back, a shared page loads or changes, or the panel is shown. So nothing lives in the world alone: a site's adapter reads the page again as it starts.

## The panel

The button opens it, a side panel in Chromium and a sidebar in Firefox, both `panel.html` showing the pages of the entry's `Router`. Its links and forms go to the running world, a form's fields as the params of the route it names. `ExtensionPanel::show_again` has it do so, and what its user was typing is kept.

## Signing in

`<ExtensionSignIn/>` lets the extension's user sign in to the atproto account they already have, on a runtime of the `atproto` feature. `<ExtensionAccount sign_in_route="account/sign-in" sign_out_route="account/sign-out"/>` in the panel says who they are and signs them in and out, by the `{SignUserIn}` and `{SignUserOut}` the scene mounts there.

```mermaid
flowchart TD
	panel["a handle typed in the panel"] --> background["the background finds the account's server"]
	background -->|identity.launchWebAuthFlow| window["a window showing that server"]
	window -->|"the extension's own address"| kept["the session, kept in this browser"]
	kept --> user["UserAccount and its Pds, at each start"]
```

- **The extension is the site's client.** It signs in as the client of the package's `<RuntimeConfig homepage>`, whose metadata lists the extension's address: `<AtprotoSignInRoutes extensions=["https://<id>.chromiumapp.org/"]/>` in the site's entry. No server of the site's stands between, and the account's own is asked for no more than the package's collections name.
- **What sites hold is not the account's.** A message read on a shared site stays in the `SharedSiteTableStore`, whoever signs in, and is never written to an account.
- **The declaration says which servers it may reach**, `providers` by name or `any_provider`. A browser holds an extension to the hosts it was built with, and a person's server is wherever they chose. With `any_provider` the policy lets every `https` host be reached, and the runtime alone holds what is read to the hosts declared.

## What leaves

The runtime reads the whole of a shared page and sends none of it but what a route declares with `Sends`: what kind of thing, a conversation or a page, and to which hosts. The hosts are enforced, while the kind is the route's author's word. Three checks come from the one declaration. `Sends::send` refuses the rest. The build gives the runtime every host the entry declared, and it sends nothing to another whatever asks (`OutboundHosts`), but for the servers its user signs in through. And the build writes them into the policy the browser itself enforces, unless the user may sign in at any provider. So an extension whose entry declares none can reach nothing.

## A reply

`SiteReplies::press` writes a reply down before the press that sends it. One cut short is looked for in its thread on the next start (`SiteReplies::recover`) and is `Unknown` where it is not there. Nothing sends it again but its user. It is written in a tab of its own (`Browser::open_tab`), behind the one its user may be writing in.

## What a page is asked

Neither browser lets an extension run text as code, so a page is asked a `PageFunction` by name. The build writes every one the runtime's plugins declare into `functions.js`, and a name not there is refused before the page hears of it. An adapter declares its own in its plugin, `app.install(ROW_COUNT)`.

`Realm::Beet` is the browser's isolated world, over the same document and out of the page's reach. `Realm::Page` is the page's own.

## What a page can do

| `PageAbility` | `web_extension`, either browser | `web_extension_full`, Chromium |
|---|---|---|
| `IsolatedRealm` | yes | yes |
| `TrustedInput`, `RoleLocator`, `Screenshot`, `Pdf` | no | until its user stops the debugger |
| `Evaluate`, `Cookies`, `Viewport` | no | no |

Input without `TrustedInput` is dispatched by script, `isTrusted` false, as `WindowPage`'s is. An adapter asks a page what it supports as it needs it, and never which runtime it is on.

## The debugger

Chromium gives an extension its debugger only as it is installed, and warns every user of it then, so an extension given one is another than the one without: the same package, built on a runtime of the `web_extension_full` feature (`beet build-extension garden --runtime=garden-extension-full`). Beet's own two are named `beet-extension-min` and `beet-extension-full`, as a page's `beet-min` and `beet-full` are. The debugger reaches far more than a page needs, so the extension guards it from its own runtime and any agent in it:

- **Only listed commands are sent**, any other refused by name. None reads a cookie, what a site stores or what it asks of the network.
- **It holds a tab only while that is on the shared site its `Page` is of**, taken hold of as the page first needs it and let go of as the tab leaves. The browser goes on holding what a background held as it died, so each lets go of that before its world starts.
- **Cancel stops it.** Chromium shows a bar in every window for as long as any tab is held. Its `Cancel` stops the debugger in every tab, past a restart, until the user starts it again from `<DebuggerSwitch start_debugger_route="debugger/start"/>` in the panel, which posts to the `{StartDebugger}` route at that path. No agent may ask that route (`UserAlone`). Each page carries on as one of an extension without it.

## Testing

`just test-extension` builds five extensions and installs them with `beet_net`'s WebDriver client. One holds a `<PageSuite/>` and runs `page_test`, the suite every provider passes, in both browsers. Another is the same given the debugger, in Chromium. The others are a `Guestbook`'s, the example of an adapter: the test shares its site from the panel, reads it, replies, waits for the browser to stop the background, wakes it and takes the site back, then with the debugger ends a background that holds a tab. The last signs its user in to an account on a `TestPds`, and restarts the browser. A driver cannot press a browser's own prompt, so each is told its answer beforehand.
