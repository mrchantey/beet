+++
title = "How to publish a package"
description = "Offer a card, a layout or a whole site under your own account, for others to use by its address."

[RouteMeta]
visibility = "unlisted"
+++

# How to publish a package

This guide shows you how to publish a package under an account of yours, for anybody to use by its address. You need the `beet` binary and an atproto account, ie the one you have on Bluesky. What you publish is public, and is kept in your account rather than at a registry.

## Say what it offers

A package is a folder with a `main.bsx`. Others can use only what it exports:

```jsx
<!-- widgets/main.bsx -->
<Package name="widgets" version="0.1.0">
	<Export path="Card.bsx"/>
</Package>
<AtprotoAccount secret="ADA_SESSION" session_store="User"
	{AtprotoIdentity{handle:"ada.example.com", did:"did:plc:.."}}/>
<CliServer {CallOnReady}>
<Router {HelpHandler}>
	<Route path="check" {Check}/>
	<Route path="publish" {Publish}/>
	<Route path="atproto"><AtprotoRoutes/></Route>
</Router>
</CliServer>
```

- `<Export>` names a file, or a folder where it ends in `/`.
- `<AtprotoAccount>` says whose package it is. Your did is what your handle stands for: `https://bsky.social/xrpc/com.atproto.identity.resolveHandle?handle=<your handle>` answers it. `secret` is any name you like for your sign in, which `session_store="User"` keeps on this machine and outside the folder.
- The routes are the commands below. `beet` has no commands of its own: each is there because an entry names it.

And the card, whose fields are what its users may set:

```jsx
<!-- widgets/Card.bsx -->
<StringField name="title"/>
<section>
	<h2>{$prop:title}</h2>
	<slot/>
</section>
```

## Sign in

```sh
beet atproto/login ada.example.com
```

Your browser opens at your own account's server, which asks whether to allow it. Once is enough on this machine.

## Look first, then publish

```sh
beet check .
beet publish . --account=ada.example.com --dry-run
```

The first names every mistake, and the second the version it would take and each record it would write, writing none. When it reads as you meant:

```sh
beet publish . --account=ada.example.com
```

Without `--account` it goes to a copy kept in the folder itself, `.beet/pds`, and nobody else can see it.

Anybody can now [use it](/docs/how-to/use-a-package) as `@ada.example.com/widgets@0.1`.

## Publish a change

Change the files and publish again. The version follows from [what you changed](/docs/versions), so a fix reaches those who ask for an update and a change that would break them is given a version they have to choose. A version once published is never rewritten.
