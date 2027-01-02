# beet

<div align="center">
  <p>
    <strong>A person-centered OS for homegrown tech</strong>
  </p>
  <p>
    <a href="https://crates.io/crates/beet"><img src="https://img.shields.io/crates/v/beet.svg?style=flat-square" alt="Crates.io version" /></a>
    <a href="https://crates.io/crates/beet"><img src="https://img.shields.io/crates/d/beet.svg?style=flat-square" alt="Download" /></a>
    <a href="https://docs.rs/beet"><img src="https://img.shields.io/badge/docs-latest-blue.svg?style=flat-square" alt="docs.rs docs" /></a>
  </p>
  <h3>
     <a href="https://beet.org">Website</a>
     <span> | </span>
    <a href="https://docs.rs/beet">API Docs</a>
  </h3>
</div>

Beet is a person-centered operating system with [ATProto](https://atproto.com) as its file system and [Bevy](https://bevy.org) as its kernel.

> 🚧 Mind your step! 🚧
>
> Beet is under construction, if this project is of interest please come and say hi in the [Beet Roomy space](https://roomy.space/did:plc:ldv7dtcgryzerqtffzmleeqm).

## Crates

The beet project structure closely resembles Bevy with modules divided into crates which can be selected via feature flags.

**readiness meter**
- 🦢 ready to go: documented and tested
- 🐣 near stable: incomplete docs
- 🐉 highly experimental: here be dragons

The `beet` crate is the Rust facade. Enable its feature flags to compose capabilities, or depend on the individual libraries below.

### Core

Cross-platform primitives shared by every other crate.

| Crate                                          | Status | Description                                          |
| ---------------------------------------------- | ------ | ---------------------------------------------------- |
| [`beet_core`](https://docs.rs/beet_core)                | 🦢      | Cross-platform types, extension traits and testing |
| [`beet_net`](https://docs.rs/beet_net)                  | 🐣      | Transport agnostic networking      |
| [`beet_action`](https://docs.rs/beet_action)            | 🐣      | Entities as functions                 |
| [`beet_scene`](https://docs.rs/beet_scene)      | 🐉      | Document parsing, scene loading, and compilation |
| [`beet_ui`](https://docs.rs/beet_ui)                    | 🐉      | Entity trees for HTML, the browser DOM, and terminals |
| [`beet_av`](https://docs.rs/beet_av)            | 🐉      | Audio devices, processing, and codecs |
| [`beet_vector`](https://docs.rs/beet_vector)            | 🐉      | Primitives, eases, timelines and renderers for vector math |
| [`beet_router`](https://docs.rs/beet_router)            | 🐉      | Transport agnostic routing     |
| [`beet_infra`](https://docs.rs/beet_infra)              | 🐉      | Infrastructure as code, built on OpenTofu            |
| [`beet_browser`](https://docs.rs/beet_browser)          | 🐣      | A package as a browser extension, working the pages its user shares |
| [`beet_async`](https://docs.rs/beet_async)              | 🐉      | Vendored bevy_async bridge for wasm and exclusive world access |

### Agents & Behavior

Behaviors built on `beet_action`, for paradigms like behavior trees, utility AI and agentic systems.

```rust
# #[cfg(feature = "action")]
# async fn run() -> beet::prelude::Result {
use beet::prelude::*;

let outcome = AsyncPlugin::world()
  .spawn((Sequence::new(), children![
    Log::new("hello"),
    Log::new("world"),
  ]))
  .call::<(), Outcome>(())
  .await?;
# Ok(()) }
```

| Crate                                            | Status | Description                                          |
| ------------------------------------------------ | ------ | ---------------------------------------------------- |
| [`beet_thread`](https://docs.rs/beet_thread)              | 🐉      | Multi-actor chat for humans and agents |
| [`beet_spatial`](https://docs.rs/beet_spatial)            | 🐉      | Spatial actions: movement, steering and robotics     |
| [`beet_ml`](https://docs.rs/beet_ml)                      | 🐉      | Machine learning actions: embeddings and RL          |

### Runtime & Tooling

| Crate                                            | Status | Description                                          |
| ------------------------------------------------ | ------ | ---------------------------------------------------- |
| [`beet-cli`](https://docs.rs/beet-cli)                    | 🐉      | The `beet` command-line runtime |
| [`beet_project`](https://docs.rs/beet_project)            | 🐉      | A project's work as documents: a tree of issues and its board |
| [`beet_factory`](https://docs.rs/beet_factory)            | 🐉      | The inbox of the software factory Beet is built in |
| [`beet_extra`](https://docs.rs/beet_extra)                | 🐉      | Extra components and systems for high-level examples |

## Bevy Versions

| `bevy` | `beet`  |
| ------ | ------- |
| 0.20   | 0.0.9   |
| 0.18   | 0.0.8   |
| 0.17   | 0.0.7   |
| 0.16   | 0.0.6   |
| 0.15   | 0.0.4   |
| 0.14   | 0.0.2   |
| 0.12   | 0.0.1   |

## Installation

Install the `beet` runtime from crates.io with its default capabilities:

```sh
cargo install --locked beet-cli
```

It is compiled on your machine, about twenty minutes on four cores, and needs [Rust](https://rustup.rs), a C compiler and CMake. The [first tutorial](https://beet.org/docs/tutorials/guestbook-scenes) goes on from here.

### From Source

What is on `main` installs from a checkout. Beet reads the dependencies it patches from [`beet_fork`](https://github.com/mrchantey/beet_fork), which has to sit beside it:

```sh
git clone https://github.com/mrchantey/beet
git clone https://github.com/mrchantey/beet_fork
cargo install --locked --path beet/crates/beet-cli
```

Use `--features` to add capabilities. The [CLI documentation](https://beet.org/docs/crates/beet-cli) describes how the runtime discovers and loads an entry.

From a Beet checkout, run an example by selecting its entry:

```sh
beet --entry=examples/hello
```

An entry declares its requirements with `<RequireCfg>`, so a leaner install fails fast with the full missing list instead of unresolved tags.

## Using Beet as a library

Most tools are an entry the `beet` runtime loads (`beet --entry=path/to/entry.bsx`), run over the types Beet's plugins register. A tool that adds its own types ships a thin runtime instead, a small `main` over the `beet` facade composing `BeetPlugins`, its own plugin and `LaunchPlugin`, the shape the [`beet-cli` docs](https://docs.rs/beet-cli) set out under "Downstream binaries". Either way you compose by the feature flags in the [Crates](#crates) table and bring the types in with `use beet::prelude::*`.

A page is a route with a render action. In an empty Cargo project with `beet = { version = "0.0.9-rc.2", features = ["router"] }`, a `main` returning `AppExit` renders one:

```rust
# #[cfg(feature = "router")]
# fn build() -> beet::prelude::AppExit {
use beet::prelude::*;

App::new()
	.add_plugins(BeetPlugins)
	.add_systems(Startup, |mut commands: Commands| {
		commands.spawn((CliServer::default(), CallOnReady::on_spawn(), children![(
			Router::with_defaults(),
			children![render_action::fixed_func_route("", || rsx! { <h1>"Hello from Beet"</h1> })],
		)]));
	})
	.run()
# }
```

`cargo run` renders the route and exits, a program that is not a server ending by writing `AppExit`; a `HttpServer` beside the `CliServer` answers the same route over http. The rendered page is a bare fragment, a real page wraps its content in a `Layout` ([beet_router](https://docs.rs/beet_router), "Layouts"). For data a runtime reaches a `BlobStore` for files and a `TableStore` for rows, target-agnostic where `std::fs` is not. A tool rarely wires pages in code at all: it keeps them in an entry the runtime loads and reaches for `fixed_func_route` only for a page a plugin builds in.

### Reading a flag, and testing a route

A route reads a flag by declaring it, a `Reflect` group taken as `Params<T>` whose doc comments become its `--help` lines. This `count` route answers `few`, and `count --long` answers `many`, alike on the command line and over http:

```rust
# #[cfg(feature = "router")]
# fn count_route() -> impl beet::prelude::Bundle {
use beet::prelude::*;

#[derive(Default, Reflect)]
struct Count {
	/// count the long way
	long: bool,
}

route::exchange(
	"count",
	Action::<Params<Count>, String>::new_pure(
		|flags| if flags.long { "many".to_string() } else { "few".to_string() },
	),
)
# }
```

Test a route by calling its action on a world from `AsyncPlugin`, with no server:

```rust
# #[cfg(feature = "router")]
# fn check() {
use beet::prelude::*;

#[derive(Default, Reflect)]
struct Count {
	long: bool,
}

let mut world = AsyncPlugin::world();
let outcome = world
	.spawn(Action::<Params<Count>, String>::new_pure(
		|flags| if flags.long { "many".to_string() } else { "few".to_string() },
	))
	.call::<Params<Count>, String>(Params(Count { long: false }));
assert_eq!(async_ext::block_on(outcome).unwrap(), "few");
# }
```

The `router` example is a fuller start, two routes answered as a command, an http listener or an interactive prompt: `cargo run --example router --features router -- --help`.

## Local Development

### Running

When editing beet itself, run the cli from source: `cargo run -p beet-cli --features=feat1,feat2 -- <args>`.

Note that testing all involves compiling *many* crates, doing so from scratch usually results in a stack overflow in the rust compiler.
To prevent this either run with RUST_MIN_STACK='some_gigantic_number', or just keep re-running the command until its all compiled.

```sh
git clone https://github.com/mrchantey/beet
git clone https://github.com/mrchantey/beet_fork
cd beet
just init-repo
just test-core
```
