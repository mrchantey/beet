+++
title = "Package versions"
description = "Which version a release of a package takes, what counts as a break, an addition or a fix, and how to see it before releasing."

[RouteMeta]
visibility = "unlisted"
+++

# Package versions

`beet check`, `beet diff` and `beet publish` below are there once your entry names each as a route, ie `<Route path="check" {Check}/>`, as [publishing a package](/docs/how-to/publish-a-package) shows. Each takes the package it is run on, ie `beet check .` in its folder.

A release takes the version its changes require. `beet release`, `beet publish` and a deploy each compare the package with its newest release, in the package's space or published, and number the new one by what a dependent of the last could notice.

## The version

The newest release is the highest one with no prerelease.

| what changed | newest is `0.0.z` | newest is `0.y.z` | newest is `1.0.0` or later |
| --- | --- | --- | --- |
| nothing | no release | no release | no release |
| a fix | next patch | next patch | next patch |
| an addition | next patch | next patch | next minor |
| a break | next patch | next minor | next major |

A dependent requiring `@beet.org/widgets@0.2.3` takes any version Cargo's [caret requirement](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html#caret-requirements) `^0.2.3` takes, so it takes every fix and addition after it and never a break. `^0.0.3` takes `0.0.3` alone.

## The declared version

The `version` of a `<Package>` is a floor. A release takes it where it is higher than what the changes require, and passes over it otherwise, so it is only ever written to go higher.

```html
<!-- the first release takes 0.1.0, and later ones follow from their changes -->
<Package name="widgets" version="0.1.0"/>

<!-- the next changed release takes 1.0.0 -->
<Package name="widgets" version="1.0.0"/>
```

- A package declaring none first releases as `0.0.0`.
- A declared prerelease, ie `1.0.0-alpha.1`, is released as written where it is the higher. It is never the newest release, so releasing other content again takes a declared `1.0.0-alpha.2`.

## What a dependent relies on

Only what the package exports counts, and the runtimes it ships. A private document, a body, a style and the entry's own urls are the package's to change under a fix, unless the entry itself is exported.

| | break | addition |
| --- | --- | --- |
| an exported name | removed, renamed, another kind of file, or made ambiguous without its extension | added |
| a prop | removed, renamed, made required, added as required, or accepting less | added as optional, made optional, or accepting more |
| a slot | removed or renamed | added |
| a `<Route path>` the document mounts, or one it renders does | removed or renamed | added |
| a request param the document reads | removed, or accepting less | added, or accepting more |
| a `<RequireCfg>` | gained or changed | dropped |
| a runtime | dropped, or a platform, crate or feature of it | gained |

Any other change is a fix, ie a default, a label or what a document paints.

- A dependency's new version is a fix, unless it changes something above. Where an exported document's props are described by a dependency's document, that dependency leaving its caret range is a break.
- A newest release whose records no longer read is a break, and the release says so.
- A collection's lexicon is numbered by none of these. Records stored under it outlive the package, and other tools read them by the lexicon they hold, so a change to a published field is refused, accepting more included, and takes a new field or a new collection name. A field is added as optional.

## Before a release

`beet check` names the version the package would release at now, and warns where that is a break. It does not warn at `0.0.z`, where no requirement reaches past the one version.

```sh
beet check examples/beetmania
```

```text
if released now: beetmania@0.2.0, a break from 0.1.4
- break: `Card.bsx` prop `title` removed
```

`beet diff` answers the same against any release, beside each file and scene that differs, and as data with `--accept=application/json`.

```sh
beet diff examples/beetmania --before=0.1.0
```

`beet publish --dry-run` shows what would be written too.

## Releases a runtime cannot read

A release records the shape of each type its scenes hold. A requirement resolves to the newest release it matches that the compiling runtime can read, passing over one written by a runtime whose types differ. Where every match is one of those, the compile is refused, naming each release and type.
