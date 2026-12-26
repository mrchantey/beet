---
name: beet-create-cli
description: Create a beet CLI, ie a CliServer root over a Router whose commands are routes, flags are request params and --help is middleware, authored as a main.bsx entry. Use when building or extending a CLI on beet.
---

# Create a beet CLI

A beet CLI is just a router: a [`CliServer`] reads the process args as a [`Request`], the [`Router`] dispatches it to a child route, and the route's response is written to stdout. There is no bespoke arg-parsing layer: a command is a route, its flags are request params, and `--help` is router middleware.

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

An extractor declares a param by taking it: one argument is both the `--help` entry and the typed read, parsed off the request before the body runs. Never pull values out one by one with `parts.get_param("..")`, which skips validation and is invisible to `--help` and to the strict refusal.

- `#[param] name: T` takes one flag. Its doc comment is the description and `#[param(short = 'm')]` adds `-m`; the macro collects the inline params into a hidden `{Action}Params` struct. This is the default, however many flags a command takes.
- `#[param(path)] name: T` takes a positional arg, a capture of the route's path (section 6).
- `name: Params<T>` takes a whole `Reflect` group, read through `Deref`. A named group exists only when more than one extractor takes it (`PackageParams`, shared by `check` and `export-pdf`), or when its extractor is hand written and declares through a type.
- `any: AnyParams` takes every param the request carries, so a strict server refuses nothing on that route (section 5).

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

Rules for a param's type, the same for a `#[param]` and a field of a `Params<T>` group:

- A field name is snake case (`[a-z][a-z0-9]*(_[a-z0-9]+)*`), refused at declaration otherwise. Its flag is its underscores as hyphens, ie `out_dir` ↔ `--out-dir`, and the field name matches too.
- A value is always `=`, never a space: `--port=80`. `--port 80` is the bare key `port` and the positional `80`. `--key:=json` passes typed JSON (`--extra:=5`, `--label:=null`), `--key:=` removes an optional field.
- `bool` → a flag (`--release`, or `=true`/`=false`), `false` when absent. `Option<T>` → optional, `None` when absent. `Vec<T>` → repeatable (`--tag=a --tag=b`, or whole: `--tag=["a","b"]`), empty when absent, a request's first item starting a fresh list. Anything else is required: a missing one answers `400` naming the flag, and `--help` lists it as required. A repeated scalar is last wins.
- A default that is not "absent" is the handler's: take `width: Option<u32>` and read `width.unwrap_or(1280)`. A bare `width: u32` makes the flag required.
- A value parses through its type's `LiteralParser`, the same table markup attributes use, so a param is typed as what it is: `store: Option<StoreUri>`, `timeout: Duration`, `created: Timestamp`, a unit enum named by its variant, a numeric primitive, `String`/`SmolStr`.
- A nested struct is a dotted group, `--markdown.frontmatter=toml`, or its fields are the parent's own flags when marked `#[reflect(@ParamOptions::flatten())]`.
- `#[param(short = 'f')]` (or `#[reflect(@ParamOptions::short('f'))]` on a group field) is an alias, `-f`, read in order with the long spelling.
- A group needs no `Default` or `#[reflect(Default)]`, the read supplies every field.
- No param takes a launch only knob's name (`--entry`, `--package`, `--required-features`, `--stage`, ..): the launch strips those from the request before the `CliServer` sees it, so the route tree refuses to build. The commands loading a package take `--package-store` for this reason.
- A markup-authored preset that flags override field by field is declared by hook and read with `apply_params`, which touches only the flags present: `#[component(on_add = RouteParams::declare::<Self, BuildWasm>)]`, then `cx.input.apply_params(&mut preset)?` (see `BuildWasmAction`).

## 4. `--help` is free

`HelpHandler` intercepts `--help`, walks the [`RouteTree`] and renders each route with the params it takes, the same set the strict refusal reads, so the help lists exactly what is accepted. Doc comments on the params become the flag descriptions, so document them. `beet --help` lists everything; `beet qrcode --help` scopes to that subtree. Each route lists its own params beneath it; the middleware and server params at or above the router are listed once under "Inherited params", grouped by extractor; the root help adds "Launch" (the launch only knobs) and "Before the build" (the prescans).

## 5. Unknown flags are refused

Every `CliServer` is strict by requirement: a request carrying a flag nothing on its route's path takes answers `400` (exit `64`) naming it and the closest one taken, so `deploy --elevate` asks `did you mean --elevated?` instead of running a plain deploy, and a misspelt command (`serv`) asks `did you mean serve?`. A nested `Router` is its own url space and is not governed, so a site a CLI serves over http still accepts `?utm_source`.

What a route takes is the union over everything that runs for it: its own action, its steps (the non-route children an `ExchangeSequence` runs, and the members of a group a `RunGroup` runs), and the middleware and servers on it and every ancestor. So a middleware reading a param takes it the same way; the macro infers subtree scope from the `Next` in its input, and the param reaches every route beneath it:

```rust
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn VerboseLogger(
	/// Log the path of every request beneath this router.
	#[param]
	verbose: bool,
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (request, next) = cx.take();
	if verbose {
		info!("{:?}", request.path());
	}
	next.call(request).await
}
```

A hand written extractor that is not an `#[action]` (a server, a `Layout`) declares from the plugin registering it, `app.install(SubtreeParams::declare_on::<MyServer, MyParams>())` (see `ServerPlugin`), or with a `SubtreeParams::declare::<Self, MyParams>` `on_add` hook.

Never allow-list a flag by name. A command running a program takes that program's flags after a `--` (section 6). One forwarding a request to another route takes `any: AnyParams` and hands on `any.undeclared(&pattern)` (see `SceneRun`), and a command line rebuilt from a request keeps only `pattern.recognised(..)`, never a typo the request carried (see `DeployGate`), the pattern being the route's own: `cx.caller.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))`. The full rule: `crates/beet_router/README.md`, Params.

## 6. Positional args

A positional arg is a capture, taken with `#[param(path)]`. Its type decides the segment, its argument name the capture's, its doc comment its `--help` line, and the args are read in the order the signature takes them, after the path the entry named:

| argument | segment | the body reads |
| --- | --- | --- |
| `#[param(path)] name: T` | `:name` | one segment |
| `#[param(path)] name: Option<T>` | `:name?` | one segment or `None` |
| `#[param(path)] name: Vec<T>` | `*name` | one or more segments |
| `#[param(path)] name: Option<Vec<T>>` | `*name?` | zero or more segments |
| `#[param(path, rest)] name: T` | `*name` | the segments joined by `/`, one value |
| `#[param(path, rest)] name: Option<T>` | `*name?` | the same, or `None` |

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
