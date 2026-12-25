+++
title = "How to keep your account your own"

[RouteMeta]
visibility = "unlisted"
+++

# How to keep your account your own

Your account on the open social network lives at a host, and your identity does not: it is a line in a public directory, your did, which says where the account is and whose keys may change it. This guide gives you a key of your own in that line and a copy of everything in the account, then uses them to undo a change you did not make, to move, and to carry on after a host is gone.

It works with an account at any host, one of beet's or Bluesky's. You need the `beet` binary with its `pds_host` feature and somewhere to keep the copy.

## Declare the copy

Put this in a folder of its own on your own machine, ie `my-account/main.bsx`, and never in anything you serve:

```html
<CliServer always=true {CallOnReady}>
<Router {HelpHandler}>
	<FsStore bx:ref="copy" path="copy"/>
	<Route path="account"><AccountVerbs copy=$entity:copy/></Route>
</Router>
</CliServer>
```

A bucket of your own does as well as a folder, an `<S3Store/>` in its place. The copy is not sealed, your private spaces among it, so keep it as you would your own letters.

## Make a key

```sh
beet account/key ada.example.com
```

It asks for your password, shows you a new key, and asks you to type it back before anything names it. Your host then sends you a code, and once you type that the key is first in your did's list. Keep it in a password manager or on paper, somewhere that is neither this machine alone nor your host: nobody can give you another.

An account at a beet host can do the same in the browser, on its `/account` page. An app that keeps you signed in tells you if your identity is changed after that.

## Take the copy

```sh
beet account/copy ada.example.com
beet account/held
```

The first copies what is public, each private space and every file, and run again adds only what is new. The second says what the copy has of each. Run the first by whatever runs things on your machine each night: nothing else does.

## Undo a change

Whoever holds a key after yours, your host above all, can change who you are. For three days you can undo it:

```sh
beet account/undo did:plc:..
```

It asks for your key and puts your did back as it was before the last change, or as it was at any of its versions with `--to=<cid>`, each listed at `https://plc.directory/<did>/log/audit`.

## Move

```sh
beet account/move ada.example.com --pds=https://pds.example.com --handle=ada.pds.example.com
```

Everything is carried to the new host first, your private spaces and their files too, and only then does it ask for the code your old host sends. Until you type it nothing the network sees has changed. Your key stays first in the list, and whoever follows you still does. A new host that asks for an invitation or an address takes `--invite` and `--email`. To go back to a host you left, which still holds the account closed, move there the same way and give the password you had.

## Carry on after a host is gone

```sh
beet account/restore --pds=https://pds.example.com --handle=ada.pds.example.com
```

With the old host gone there is nobody to ask for a code, so it asks for your key instead, and builds the account at the new host out of the copy. The list of keys is then yours and the new host's, and any other is left off, since nothing tells one of yours from the lost host's. Whatever you wrote since the last copy is lost with the host.
