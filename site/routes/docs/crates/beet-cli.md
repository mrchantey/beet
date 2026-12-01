+++
title = "beet-cli"

[RouteMeta]
visibility = "unlisted"
+++

# beet-cli

`beet-cli` is the `beet` command-line tool, and it is itself a beet runtime whose commands are declared in an entry document. Rather than treating the CLI as a special case, every command is an [`Action`] served as a route on a [beet_router](/docs/crates/beet_router) backed by a `CliServer`. So `beet --help` lists the routes and `beet <command>` dispatches one, the same dispatch a beet HTTP server would use. The command line is just another interface over the same routing tree.

| Command | Description |
|---|---|
| `run-wasm` | Cargo runner for `wasm32-unknown-unknown` targets |
| `build-wasm` | Build a package for the browser (eg the `beet-min`/`beet-sw`/`beet-full` browser binaries) |
| `check` | Lint an entry's routes, exiting non-zero on an error |
| `compile` | Compile an entry into its package records under `.beet/pds` |
| `release`, `publish` | Freeze a package's branch as a release, then make it public |
| `export-static` | Write a site's static `dist/` |
| `export-pdf` | Render a route to PDF |
| `screenshot` | Capture a url as a png |
| `store-sync` | Copy one store into another |
| `analytics summary` | Summarize a site's analytics |
| `vault`, `secrets` | The age identity and the secrets document |

Serving a site is not a command: a site entry is its own CLI and names its own verb, ie `beet --entry=site serve --server=http`.

```sh
cargo binstall beet-cli    # or cargo install beet-cli --all-features
beet --help
```

Running an entry is the zero-command path: `beet` discovers a `main.bsx` by walking the cwd and its ancestors, `--entry` names an entry file or a directory holding one, and `--required-features=a,b` verifies the installed binary was compiled with those cargo features (entries also declare their own requirements with `<RequireCfg>`):

```sh
beet --entry=examples/hello
beet --entry=examples/perceive_act/main-v1.bsx
```

A flag no command takes is refused rather than ignored: every `CliServer` is strict by requirement, so a typo like `deploy --elevate` answers `did you mean --elevated?` before anything runs, while a site served over http keeps accepting whatever a link carries (the [`beet_router` README](https://github.com/mrchantey/beet/blob/main/crates/beet_router/README.md#params), Params).
