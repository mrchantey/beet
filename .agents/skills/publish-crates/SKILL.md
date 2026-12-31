---
name: publish-crates
description: Publish beet's crates to crates.io, and prove beforehand that `beet-cli` installs from them. Covers the order they and beet_fork's crates go up in, crates.io's limits and carrying on after a stop. Use when releasing beet's crates, changing their version, or when `just check-installs` fails. Not for beet packages (`beet publish`) or the website (`infra-deploy`).
---

# Publish the crates

Publishing cannot be taken back: a version is held forever and at best yanked. It is started on the operator's word alone, from a machine signed in with `cargo login`, over a commit whose night was green.

`crates.py`, beside this file, is the one source of what goes up and in which order: every crate of the workspace and each fork one depends on, a crate after all it names, what it tests with too.

## The version

Every crate shares one, `version` under `[workspace.package]` in the root `Cargo.toml`, repeated by each `path` dependency beside it, since a crate on crates.io names the others by version. Change them all together:

```sh
cargo set-version --workspace <version>
```

A fork has its own, `<base>-beet.<n>` (`beet_fork`'s `AGENTS.md`). One changed since it was published takes the next `n`, in its manifest and in beet's, or what is published is the older one.

`cargo install beet-cli` never picks a prerelease: it takes the newest version without one, so a release candidate reaches only who asks for it by `--version`.

## Before

1. `just check-installs`, which each night runs too. It packages each crate in order, serves the packages as crates.io would, installs `beet-cli` from them by the line the docs give, with the newest stable Rust and away from this workspace, and runs a page. It finds what no build here can, ie a file a crate includes from outside its package, which 0.0.8 and 0.0.9-rc.1 were both published with.
2. `just check-released`, the suites without the crates `[patch.crates-io]` holds, which no published crate gets.
3. `CHANGELOG.md` has the version's section.
4. Both checkouts, beet and `beet_fork`, are clean and at the commits the night passed, since what is uploaded is what the folder holds.

## Publish

```sh
just publish --dry-run
just publish
```

The first prints what would go up, in order, with each wait. The second does it, passing over whatever crates.io holds already, so after a stop it is run again and carries on. Both refuse a package holding a file git does not, ie the `.beet/` an example leaves once it has run: leave it out in its manifest's `include`, never by deleting it from this machine.

crates.io takes [five new names at once and then one each ten minutes](https://crates.io/docs/rate-limits), and thirty new versions at once and then one a minute. A release adding many crates therefore takes hours, and the dry run says how many waits.

## After

Install it as a stranger would, with `--version` for a release candidate, and run a page:

```sh
cargo install --locked beet-cli --version <version> --root "$(mktemp -d)"
```
