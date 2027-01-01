+++
title = "How to make a site from a folder of markdown"

[RouteMeta]
visibility = "unlisted"
+++

# How to make a site from a folder of markdown

This guide shows you how to serve a folder of markdown files as a site with a header, a sidebar and a color of its own. It needs the `beet` binary, which the [first tutorial](/docs/tutorials/guestbook-scenes) installs.

You will end with this folder:

```text
field-notes/
  main.bsx
  templates/Layout.bsx
  routes/index.md
  routes/birds.md
```

If the folder is in a git repository, first add `.beet/` to its `.gitignore`. Beet makes that folder beside yours, and it holds what your files compile into.

## Write the pages

Every file under `routes` is a page, at the path its name gives it, and `index.md` is its folder's own. The first is `routes/index.md`:

```md
+++
title = "Home"
+++

# Field Notes

Start with the [birds](/birds).
```

The second is `routes/birds.md`:

```md
+++
title = "Birds"

[RouteMeta]
order = 1
+++

# Birds

- **Magpie**, by the gate
```

The part between the `+++` lines is optional. `title` is what the sidebar and the browser tab call the page, and `order` places it in the sidebar. To keep an unfinished page out of the published site, write `draft = true` beneath its title. The page and its file are then left out of what you publish, and a repository which is itself public still shows the file.

## Write the layout

The layout is what every page is drawn inside, each page taking the place of `<slot/>`. Write it as `templates/Layout.bsx`:

```jsx
<PageShell flow=ShellFlow::Document>
	<Header/>
	<div class="container">
		<RouteSidebar/>
		<main>
			<slot/>
		</main>
	</div>
	<Footer/>
</PageShell>
```

## Serve the folder

Write `main.bsx`:

```jsx
<RuntimeConfig title="Field Notes" description="What I saw and where"/>
<CallOnReady {(CliServer, HttpServer{port:8080})}>
<Router {(HelpHandler, Layout(Document("templates/Layout.bsx")), Theme{color:"#2f6f4f"})}>
	<ClientIoRoute/>
	<RoutesFolder src="routes"/>
</Router>
</CallOnReady>
```

`<RuntimeConfig>` names the site in its header and footer, and `Theme` draws every color of it from the one you give. The footer also says `stage=dev`, until the site is published, and a version once the package [declares one](/docs/versions). Start it:

```sh
beet --server=http --watch
```

Open `http://127.0.0.1:8080` and leave it open while you write. Each save shows in the browser by itself, which is what `<ClientIoRoute/>` is for, and a new file under `routes` is a new page. A mistyped tag or a link to a page that isn't there is named in the terminal, with its file and line. Where something else uses port 8080, add `--port=8081` or any other.

To have every page checked at once, add `<Route path="check" {Check}/>` to the router and run `beet check .`, which names each mistake and opens none of them.

## Put pictures beside the pages

A picture can live in the folder of the page that shows it. For a folder `routes/walks`, add a route for its files beside the `<RoutesFolder>` in `main.bsx`:

```jsx
<Route path="walks" {ServeBlobs} {FolderPath("routes/walks")}/>
```

`routes/walks/heron.png` is then at `/walks/heron.png`, and a page in that folder shows it with `![A heron](/walks/heron.png)`. The pages answer at their own addresses as before. Every file in the folder is served, the text a page was written in too.

## Read it without a browser

The same pages answer on the command line, where a page is a command:

```sh
beet birds
```

`beet --help` lists them all.

## Where to go from here

- If a page needs more than markdown, name it `.bsx` instead. [Scenes](/docs/scenes) explains what one can hold.
- If part of the site needs its own layout, a blog or more styling, [beetmania](https://github.com/mrchantey/beet/tree/main/examples/beetmania) is a larger site made the same way, and does each.
- If a project's open work should show as a board, see [How to keep your work on a board](/docs/how-to/work-board).
