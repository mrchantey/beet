+++
title = "Docs"

[RouteMeta]
order = 0
expanded = true
visibility = "unlisted"
+++

# Beet

Beet is an operating system built around a person rather than a machine. The software you build on it is a package of scenes, records and blobs that belongs to an account, and can be accessed via browser, terminal, ssh session or desktop window.

> 🚧 Beet is pre-release and under active construction. If it sounds interesting, come and say hi in the [Beet Roomy space](https://roomy.space/did:plc:ldv7dtcgryzerqtffzmleeqm).

New here? The [first tutorial](/docs/tutorials/guestbook-scenes) installs `beet` with one command and has a page of yours running a minute later. If you came to make a site, go on to [making one from a folder of markdown](/docs/how-to/markdown-site).

## How it works

Beet is built on the [Bevy](https://bevy.org) game engine, and everything in beet, from a ui tree to a router to a cloud deploy, is Entity Component System (ECS) data. A package is a unit of software, its sources and its compiled scenes alike, kept in the account's PDS, and a runtime is a binary that runs one, doing nothing until given a package, whose entry document, `main.bsx`, compiles to the scene it activates, the data driven entry point to the program. Servers, routes, behaviors and deploys are entities declared there or in the documents it pulls in, and behavior is spelled as actions, entities that behave like functions. The [glossary](/docs/glossary) has one meaning for each of these words.

Because behavior lives in scenes rather than compiled control flow, software stays open while it runs, ready for you, your collaborators and your agents to inspect and reshape.

## Malleable

Malleability in beet is a slope rather than a cliff, with a real mechanism at every level of involvement, and each layer stays open while the software runs.

- [**Scenes**](/docs/scenes) reshape software as it runs. Since behavior is data, changing a thing means editing a scene, in a text editor, in the scene editor on any surface, or through an agent, with no fork, no rebuild and no redeploy.
- [**Scripts**](/docs/scripts) add behavior a scene has no words for. A script is itself a scene, one `RunScript` entity with its source as a child, that runs in QuickJS under declared resource ceilings with no ambient authority, reaching the world only by asking, one call at a time, over a channel the host serves and can refuse.
- [**Plugins**](/docs/plugins) extend the engine itself. A beet runtime is plugins all the way down, with engine internals, libraries and your own code all taking the same shape, so extending beet is the same act as building with it.

A person tweaking a value in a scene today can reach for a script tomorrow and a plugin after that, without the thing they made ever being thrown away and rewritten.

## Agnostic

A runtime does nothing by default and assumes nothing about what you are making, and everything it stands on is a swappable stack.

- **Surfaces.** The same scene renders to the DOM, to a terminal grid, to html, markdown and plaintext, and drives a windowed Bevy `App`. A binary lacking a capability leaves those components inert rather than failing.
- **Domains.** The same capabilities serve web sites, games, robots, infra deploys and agent harnesses, since each is a scene of actions.
- **The stack.** The http server, the renderer, the blob store and the filesystem are interfaces with more than one implementation and none privileged, so a server runs on wasm and a terminal ui runs over ssh. Keep what you love and swap out the rest, in the spirit of Bevy's plugins and atproto's credible exit.

## Decentralized

A package belongs to an account and runs the same everywhere. Identity and sync sit above it as capabilities the package does not depend on, atproto first.

- **Your account.** Your software is records and blobs in a package, kept on your atproto PDS and synced with every device you run it on, one account among many.
- **Local-first.** A package works with no network at all, on a plain directory or in a browser's storage, and syncs when a network appears.
- **Honest formats.** Import is generous, so markdown, html, BSX or a whole directory come in, and export is honest, giving back the format you asked for without promising byte identity. A git repo can stay the source of truth for a large project, pushed into the package one way.
- **An open format.** The [scene format](/docs/scenes) is designed to outgrow beet, so other software can read what you made.

## Where to go next

- [Tutorials](/docs/tutorials) build one guestbook three times over, once at each layer of malleability, and the first installs `beet`. Start here if you are new.
- [How-to guides](/docs/how-to) take one task from start to finish, ie making a site from a folder of markdown, or keeping a project's work on a board.
- [Scenes](/docs/scenes), [Scripts](/docs/scripts) and [Plugins](/docs/plugins) explain the three layers, and the scenes page carries the draft standard beet implements.
- [Timelines](/docs/timelines) explains how beet keeps what happens over time, and [How to animate a picture](/docs/animate-a-picture) makes one, from a drawing to a page and a video.
- [Formulas](/docs/formulas) lists what a table's cells can compute, and [Charts](/docs/design/charts) shows how its figures are drawn.
- [Secrets](/docs/secrets) goes from nothing to a checked secrets document: one age identity per person, and no `.env`.
- [Package versions](/docs/versions) says which version a release takes and what a dependent can rely on.
- [Glossary](/docs/glossary) contains a list of terms from the perspective of beet.
- [Crates](/docs/crates) explain what each piece of beet does and how they fit together.
- [Design](/docs/design) covers the target-agnostic design system.
- [About](/docs/about) argues the three principles, tells the story behind the project and collects the reading that shapes its direction.

The [blog](/blog) follows the project's month-to-month development, and the per-crate [API docs](https://docs.rs/beet) cover the details.
