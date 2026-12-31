+++
title = "beet-cli"

[RouteMeta]
visibility = "unlisted"
+++

# beet-cli

`beet-cli` is the `beet` command-line tool, and it is itself a beet runtime whose commands are declared in an entry document. Rather than treating the CLI as a special case, every command is an [`Action`] served as a route on a [beet_router](/docs/crates/beet_router) backed by a `CliServer`. So `beet <command>` dispatches a route, the same dispatch a beet HTTP server would use, and `beet --help` lists them, a line each, with `beet <command> --help` for all that one takes. A `CliServer{help:false}` lists nothing. The command line is just another interface over the same routing tree.

The commands are the entry's, so the ones below are there when `beet` runs beet's own `main.bsx`, from a checkout of [the repository](https://github.com/mrchantey/beet). In a directory of your own `beet` has the routes your `main.bsx` declares and no others, and where there is no `main.bsx` it says what it is and lists the flags it launches with. `beet --version` prints its version anywhere.

| Command | Description |
|---|---|
| `run-wasm` | Cargo runner for `wasm32-unknown-unknown` targets, `runner = 'beet run-wasm --'` |
| `build-wasm` | Build a package for the browser (eg the `beet-min`/`beet-sw`/`beet-full` browser binaries) |
| `check` | Lint an entry's routes, exiting non-zero on an error |
| `compile` | Compile an entry into its package records under `.beet/pds` |
| `release`, `publish` | Freeze a package's branch as a release, then make it public |
| `export-pdf` | Render a route to PDF |
| `screenshot` | Capture a url as a png |
| `store-sync` | Copy one store into another |
| `analytics summary` | Summarize a site's analytics |
| `vault`, `secrets` | The age identity and the secrets document |

Serving a site is not a command: a site entry is its own CLI and names its own verb, ie `beet --entry=site serve --server=http`.

```sh
cargo install --locked beet-cli
```

On 64-bit Linux it is also there to download, as `beet-full`: every capability that needs no library of the machine's, so all but windows, machine learning and audio and video devices, on any system with glibc 2.30 or later (Ubuntu 20.04, Debian 11, Fedora 31):

```sh
curl -fL "https://beet.org/runtime/beet-full?machine=$(uname)-$(uname -m)" | tar xz
```

Running an entry is the zero-command path: `beet` discovers a `main.bsx` by walking the cwd and its ancestors, `--entry` names an entry file or a directory holding one, and an entry declares its requirements with `<RequireCfg>`, refused by a binary built without them:

```sh
beet --entry=examples/hello
beet --entry=examples/perceive_act/main-v1.bsx
```

A flag no command takes is refused rather than ignored: every `CliServer` is strict by requirement, so a typo like `deploy --elevate` answers `did you mean --elevated?` before anything runs, while a site served over http keeps accepting whatever a link carries (the [`beet_router` README](https://github.com/mrchantey/beet/blob/main/crates/beet_router/README.md#params), Params).
