+++
title = "How to use somebody else's package"
description = "A card, a layout or a picture somebody published, used in a site of yours and updated when you choose."

[RouteMeta]
visibility = "unlisted"
+++

# How to use somebody else's package

This guide shows you how to use what another package offers, ie a card, in your own site, and how to take a newer version of it. It needs the `beet` binary and a site to put it in, as [the site guide](/docs/how-to/markdown-site) makes.

A package is somebody's program, so link only one from somebody you trust, as you would install one.

## Name the package

Name your own package and, inside it, the one you want. Its address is the handle of who published it, its name and the version you are after:

```jsx
<!-- main.bsx -->
<Package name="garden" version="0.1.0">
	<Dependency package="@ada.example.com/widgets@0.1"/>
</Package>
```

One in a folder beside yours takes a path in place of an address, `<Dependency path="../widgets"/>`.

## Show what it offers

Everything the package exports is found beneath its name. Its `Card.bsx` is `widgets/Card.bsx` in any page of yours:

```jsx
<Instance document="widgets/Card.bsx" props={title:"Beets"}>Sown in <b>March</b></Instance>
```

What goes between the tags fills the card's slot, and `props` its fields. A file the package doesn't export is refused, naming it. Where two packages have one name, give one another: `<Dependency alias="ada" package="@ada.example.com/widgets@0.1"/>`, then `ada/Card.bsx`.

Start the site as you always do. The first start fetches the package and writes the exact version it took to `derived/dependencies.json`. Commit that file, so that everybody who has your site has the same version.

## Take a newer version

Nothing updates by itself: a site keeps the version in that file until you ask for another. Asking is a command, and a command is a route of your own entry, so add it once beside your pages:

```jsx
<Route path="compile" {Compile}/>
```

Your entry needs a `CliServer` to answer it, `<CallOnReady {(CliServer, HttpServer{port:8080})}>`. Then:

```sh
beet compile . --update
git diff derived/dependencies.json
```

An update stays within the version you wrote. `@0.1` takes `0.1.5` and never `0.2.0`, which is where a [change that breaks yours](/docs/versions) goes, so to take that one write `@0.2` yourself. Look at your pages before you commit, and to go back restore the file.

## Where to go from here

- To offer something of your own, [publish a package](/docs/how-to/publish-a-package).
- To use only the fields of somebody's document, without linking it, [share a shape](/docs/how-to/share-a-shape).
