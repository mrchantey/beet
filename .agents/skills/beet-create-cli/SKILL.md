---
name: beet-create-cli
description: Create a beet CLI, ie a CliServer root over a Router whose commands are routes, flags are request params and --help is middleware, authored as a main.bsx entry. Use when building or extending a CLI on beet.
---

# Create a beet CLI

A beet CLI is just a router: a [`CliServer`] reads the process args as a [`Request`], the [`Router`] dispatches it to a child route, and the route's response is written to stdout. There is no bespoke arg-parsing layer: a command is a route, its flags are request params, and `--help` is middleware the `CliServer` declares.

The canonical example is beet's own entry, `main.bsx` at the root of the checkout holding this skill, served by the `beet` binary (`crates/beet-cli`). Read it alongside this skill, with `crates/beet-cli/README.md` for entries and downstream binaries. Bare paths below are relative to that root.

## 1. The entry

A CLI is an entry document: a one-shot `CliServer` root with a `Router` child, each command a `<Route>` beneath it, its path the command's name and its action spread on it.

```bsx
<CliServer always=true {CallOnReady}>
<Router {HelpHandler}>
	<Route path="run-wasm" {RunWasm}/>
	<Route path="check" {Check}/>
	<Route path="qrcode" {QrCode}/>
</Router>
</CliServer>
```

- `CallOnReady` calls the root with the process request once the entry builds; `CliServer` routes it into the `Router` and streams the response to stdout, mapping a non-OK status to a non-zero exit code.
- `always=true` dispatches on every boot regardless of `--server`, for a root that is purely a command dispatcher (see the `CliServer::always` docs).
- A `CliServer` is strict by requirement: a flag nothing on the dispatched route's path takes is refused rather than ignored, see section 5.
- The entry names every command: `<Route path="qrcode" {QrCode}/>` is `beet qrcode`, and an enclosing `<Route path="secrets">` groups its commands as `beet secrets/get`. An action never names itself, it declares only what it takes. From Rust the same mount is `route::new("qrcode", QrCode)`.
- From Rust, `Router::with_defaults()` is the batteries-included bundle: `Router` plus `RequestLogger`, `HelpHandler`, `NavigateHandler` and the default app routes.

## 2. A command

A command is an `#[action(exchange)]` async fn returning `Result<String>`, the string being the response body, with its positional args and flags taken in its signature (section 3). `exchange` adapts the action's own input and output to a request and a response, and is written on every command but one that is already `Request -> Response`, where it is a compile error. A route whose action can answer no request is refused as the route tree builds. Derive `Reflect` + `#[reflect(Component)]` and register the type in the crate's plugin (`app.register_type::<QrCode>()`, see `CliCommandsPlugin`) so an entry resolves its spread.

```rust
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn QrCode(
	/// The text/url to encode.
	#[param]
	input: String,
	/// The output file path, defaults to `qrcode.png`.
	#[param]
	output: Option<String>,
) -> Result<String> {
	let output = output.as_deref().unwrap_or("qrcode.png");
	// ..
	Ok(format!("wrote qr code to {output}"))
}
```

An action taking params returns `Result`, so a bad param is the caller's `400` (exit `64`). It reads them off its request: one naming no input of its own takes the `RequestParts`, and a command needing the world, the path or a richer response takes `cx: ActionContext<RequestParts>` (or `Request`) and returns `Result<Response>` (see `ExportPdf`).

## 3. Params: declare by taking

A command takes each input as an argument, which is both its `--help` entry and its typed read. Never pull values out one by one with `parts.get_param("..")`, which skips validation and is invisible to `--help` and to the strict refusal. Take a flag inline, `#[param] name: T`, however many a command has, and name a `Params<T>` group only when more than one command shares it, as `check` and `export-pdf` do `PackageParams`.

Every kind may sit in one action, as in `ExportPdf`:

```rust
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn ExportPdf(
	/// Disable page margins.
	#[param]
	no_margin: bool,
	// ..
	package: Params<PackageParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	// ..
}
```

A group is a plain `Reflect` struct whose doc comments are the flag descriptions, and which may hold a path param too, a field marked `ParamOptions::path()`, or `rest()` for one taking the rest of the path:

```rust
/// The package every package-loading command loads, and the store it loads through.
#[derive(Reflect)]
pub(crate) struct PackageParams {
	/// The package: its entry document, or the folder holding one.
	#[reflect(@ParamOptions::rest())]
	package: SmolPath,
	/// The store the package loads through, eg
	/// `--package-store=s3://my-bucket`.
	package_store: Option<StoreUri>,
}
```

What each kind declares, how a value is spelled and which types are required, optional or repeatable: `crates/beet_action/README.md`, "Params: declare by taking". Two things a CLI author meets first:

- A value is always `=`, never a space: `--port=80`. `--port 80` is the bare key `port` and the positional `80`.
- No param takes a launch only knob's name (`--entry`, `--package`, `--stage`, ..), which the launch strips from the request, so the route tree refuses to build. The commands loading a package take `--package-store` for this reason.

## 4. `--help` is free

Every `CliServer` answers `--help` for its command line (`CliServer{help:false}` turns it off), and a router spreading `HelpHandler` answers `?help` for every request beside it. Either walks the [`RouteTree`] and renders each route with the params it takes, the same set the strict refusal reads, so the help lists exactly what is accepted. Doc comments on the params become the flag descriptions, so document them. `beet --help` lists each command and flag on a line; `beet qrcode --help` scopes to that subtree. Each route lists its own params beneath it; the middleware and server params at or above the router are listed once under "Inherited params", grouped by extractor; the root help adds "Launch" (the launch only knobs) and "Before the build" (the prescans).

## 5. Unknown flags are refused

Every `CliServer` is strict: a flag nothing on the dispatched route's path takes answers `400` (exit `64`) naming the closest one taken, so `deploy --elevate` asks `did you mean --elevated?` instead of running a plain deploy. It holds what was typed alone, so an `HttpServer` beside it opens a link holding `?utm_source=..`. What a route takes is its own params and those of its steps, middleware and servers, so a flag every command shares, ie a `--verbose`, is a `#[param]` of a middleware on the `Router` (`HelpHandler`'s `help` is one).

Never allow-list a flag by name. A command running a program takes that program's flags after a `--` (section 6). One forwarding a request to another route takes `any: AnyParams` and hands on `any.undeclared(&pattern)` (see `SceneRun`), and a command line rebuilt from a request keeps only `pattern.recognised(..)`, never a typo the request carried (see `DeployGate`), the pattern being the route's own: `cx.caller.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))`. The full rule: `crates/beet_router/README.md`, Params.

## 6. Positional args

A positional arg is a capture, taken with `#[param(path)]`, its type deciding how many segments it reads (the table in `crates/beet_action/README.md`, "Params: declare by taking"). Args are read in the order the signature takes them, after the path the entry named.

- A directory, a file or a url is a `rest`, since its slashes split it into segments: `beet check examples/beetmania`, `beet screenshot http://localhost:8337/docs`.
- A path param is never a flag: `beet secrets/get --name=x` is refused as positional. A missing required one answers `400` (exit `64`) naming it.
- Text opening with `--` follows a bare `--`, which ends the flags: `beet post -- '--new is a flag'` fills a route's greedy capture whole. A route taking the tail itself, as `nested_args` or `AnyParams`, keeps it whatever it captures, how `secrets/exec` receives the command it runs.
- Never read `cx.input.path()` by position: where a command is mounted is the entry's to choose, so a segment's index means nothing to it.

A program a command runs, with every flag that is its own, is the tail: `#[param] nested_args: Vec<String>`, as `SecretsExec` and `RunWasm` take it. Without the `--` an `--entry` meant for the program is read as this launch's.

## 7. Output and content negotiation

The body is rendered per the `--accept` header (default: ansi-term, then text, markdown, json). A plain `Ok(String)` prints as text; a scene route (eg `render_action::async_route`) renders through the beet_ui pipeline, so `--accept=text/html` yields HTML and the default yields styled terminal output. Rendering requires `RouterPlugin`, part of `BeetPlugins` under the `router` feature.

## 8. Shipping the CLI

The `beet` binary links capabilities but ships no commands: on startup it discovers `main.bsx` by walking the cwd's ancestors (`--entry=<path>` overrides), builds it, and the root's `CallOnReady` dispatches the process request. A command defined in beet itself is a spread any `beet` resolves once its plugin registers it (`CliCommandsPlugin`).

A command defined in a downstream crate is a type no beet build can know, so that crate builds its own binary: a thin `main` adding `(BeetPlugins, MyCratePlugin, LaunchPlugin)`, with the same entry resolution and lifecycle (`crates/beet-cli/README.md`, Downstream binaries). Its `main.bsx` declares `<RequireCfg cfg="feature:cli"/>` so the stock `beet` refuses the load rather than running a tree with the commands missing.

## Reference

- `main.bsx`: beet's own command entry
- `crates/beet-cli/README.md`: entries, downstream binaries
- `crates/beet-cli/src/main.rs`: the stock runner
- `crates/beet-cli/src/commands/mod.rs`: `CliCommandsPlugin`, registering every command
- `crates/beet-cli/src/commands/qrcode.rs`: a command taking inline `#[param]`s
- `crates/beet-cli/src/commands/export_pdf.rs`: a positional and inline `#[param]`s beside the shared `Params<PackageParams>`
- `crates/beet-cli/src/commands/run_wasm.rs`: a greedy path param beside `AnyParams`
- `crates/beet_router/src/router/site/help.rs`: `HelpHandler`, middleware taking `#[param] help`
- `crates/beet_net/src/types/route_params.rs`: `Params<T>`, `AnyParams`, the two scopes, `SubtreeParams::declare_on`
- `crates/beet_net/src/server/cli_server.rs`: `CliServer`; `server_plugin.rs` declares what each server reads
- `crates/beet_net/src/server/reject_unknown_params.rs`: the `RejectUnknownParams` marker every `CliServer` requires
- `crates/beet_router/src/router/policy/reject_unknown_params.rs`: the router side refusal and the misspelt route
- `crates/beet_router/src/router/model/params_query.rs`: `ParamsQuery`, the one collector of a route's params
- `crates/beet_infra/src/wasm/build_wasm.rs`: a markup preset declared by hook and read with `apply_params`
- `crates/beet_router/src/extra/default_router.rs`: `Router::with_defaults`
