# beet_browser

Beet as a browser extension: a person's own browser, already signed in, worked from inside by the same `Page` and `Browser` (`beet_net`'s `page` module) a WebDriver drives from outside. One extension runs in Firefox and in Chromium.

An extension is a package like any other. Its entry declares the browser runtime it carries and what the browser is told of it:

```html
<Package name="garden" version="0.1.0">
	<Runtime name="garden-extension" platform="browser" features=["web_extension"]/>
</Package>
<BrowserExtension title="Garden" gecko_id="garden@example.org"/>
<Router>
	<ExtensionBrowser/>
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
```

## What a page is asked

Neither browser lets an extension run text as code, so a page is asked a `PageFunction` by name. The build writes every one the runtime's plugins declare into `functions.js`, and a name not there is refused before the page hears of it. An adapter declares its own in its plugin, `app.install(ROW_COUNT)`.

`Realm::Beet` is the browser's isolated world, over the same document and out of the page's reach. `Realm::Page` is the page's own.

## What it lacks

`ExtensionPage` has `PageAbility::IsolatedRealm` and no other. Its input is dispatched by script, `isTrusted` false, as `WindowPage`'s is.

## Testing

`just test-extension` builds an extension whose entry holds a `<PageSuite/>`, installs it in each browser with `beet_net`'s WebDriver client and has it run `page_test`, the suite every provider passes.
