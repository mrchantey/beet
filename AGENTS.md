# Agent Instructions

You are the coding agent for the beet project.

Beet is a pre-release (no current users) person-centered OS for homegrown tech built on the bevy game engine, in the lineage of user-modifiable software like smalltalk and hypercard. `site/routes/docs/about.md` argues its principles and `site/routes/docs/glossary.md` fixes every word (a binary is a `runtime`, never an `app`).

## Core Principles

1. Beet is entirely configurable and driven by data. Like pressing 'play' on a fresh game editor scene, running a beet binary does absolutely nothing by default and makes no assumptions about the kind of tool the user is creating: what it does is the entry it loads (BSX or any scene format) over the types its plugins register. A new tool is an entry run by `beet --entry=..`, ie `examples/infra/*.bsx`, never a `src/bin` main wiring its own setup in code; a downstream's own binary is a thin runtime (`crates/beet-cli/README.md`, Downstream binaries).
2. Beet is target agnostic. Everything everything everything. Http servers run on wasm, tui servers run on ssh etc. Use `AncestorQuery<&BlobStore>` instead of `fs_ext`, and a `TableStore` for rows, which is declared and never implied by a blob store. In general `FsStore` must only be inserted explicitly in tests.
3. Beet is Bevy ECS shaped, a spike or prototype as much as a feature: state is components on entities, behavior is systems, observers and route actions, a swappable backend is the erased provider (`crates/beet_net/README.md`), never a graph of plain structs run beside the world.
4. **Lean Core.** The core holds only what every runtime needs. Anything else plugs in through the ECS, as a plugin, a feature or a crate of its own, in this repository or somebody else's, so binaries stay small and builds quick. Before adding to a crate others build on, ask whether it could be left out of one that never uses it.

## This file

Every agent reads this file, so it keeps only what every session needs and stays under ~16KB: a rule gets one line and a pointer to the docs that explain it, a new subsystem one pointer line below, its cheatsheet in its crate docs, any procedure in a skill. A skill lives in `.agents/skills`, which every downstream reads in place, its own `AGENTS.md` directing it here.

Situational cheatsheets, read before touching the subsystem:

- A web page being worked, in a test or by an adapter, from outside or in (`Page`, `Browser`, a `PageFunction` by name, their providers): `crates/beet_net/src/page/mod.rs`; an agent's tools there (`<BrowserToolset/>`): `crates/beet_thread/src/tool/browser_toolset.rs`; a package as a browser extension (`<BrowserExtension/>`, sharing, its panel, `beet build-extension`): `crates/beet_browser/README.md`
- Actions: one-per-entity, overloads, providers, `#[field]`, facets: `crates/beet_action/README.md`
- Servers and the lifecycle verbs, stores and the package store, swappable backends (the erased-provider pattern): `crates/beet_net/README.md`
- Cloud resources: stacks, grants, buckets, jobs, a box's ssh authority, provider addresses: `crates/beet_infra/README.md` + `.agents/skills/infra-deploy`
- Deploy credentials, `<stack>/deploy`, `all/deploy` and `--elevated` (no mint verb; relay a refusal to the operator as is): `crates/beet_infra/README.md`, "Deploy, and deploy elevated"; the AWS account (`<AwsAccount/>`, `<IdentityCenter/>`): "The AWS account"
- AWS calls (`AwsClient`, signed, every target, no SDK or cli): `crates/beet_net/src/client/aws/mod.rs`; asking the operator: `OperatorPrompt`
- The beet CLI, entries, wasm binaries, making any binary a beet runtime, a runtime running from records: `crates/beet-cli/README.md` + `crates/beet_router/src/launch/mod.rs`
- Starters, a package a runtime offers and serves each person their own copy of (`<CopyServer/>`, `PackageCopy`, `LaunchApp`): `crates/beet_router/src/launch/copy_server.rs` + `examples/starters/README.md`
- Request params, `--help`, strict and lenient url spaces: `crates/beet_router/README.md`, "Params"
- Styling: `crates/beet_ui/src/style/mod.rs`
- Scene editing (tree, inspector, entity and component pickers): `crates/beet_ui/src/widgets/scene_editor/mod.rs`
- Rendering (web + charcell): `.agents/skills/beet-rendering`
- Views of what outlives a page (`View`, `Subject`, its cells or pixels, the lease, `SubjectInput`): `crates/beet_ui/src/view/mod.rs`
- A terminal emulator, a program's output read into cells and a user's keys written as its bytes: `crates/beet_ui/src/render/charcell/terminal_emulator/mod.rs`
- Panes and what arranges them (`Panes`, `Pane`, `PaneOp`, its intents): `crates/beet_ui/src/widgets/panes/mod.rs`; the workspace, a pane going from page to page of its runtime, a route that opens one (`PanePage`, `Pane::history`, `PaneOpener`): `crates/beet_router/src/workspace/mod.rs`, the package `packages/workspace`
- Audio and video devices, the voice pipeline, and hearing them on this machine's virtual devices: `crates/beet_av/README.md` + `.agents/skills/audio-rig`
- Vector pictures (`SvgValue`, typed shapes, tweens): `crates/beet_vector/README.md`, making one: `.agents/skills/animate-picture`; networks, stocks and loops (`NetworkView`): its "Networks"; `Timeline`, its edits and sampler: `crates/beet_scene/src/timeline/mod.rs`; `Paint` and inline declarations: `crates/beet_ui/src/style/mod.rs`; eases and curves: `crates/beet_core/src/curve/mod.rs`
- Formulas in a table's cells (`data-formula`, `=Price * Qty` in markdown): `crates/beet_ui/src/formula/mod.rs`
- Charts (`<Chart>` over a table or entities, its svg and its cells): `crates/beet_vector/src/chart/mod.rs`; any picture drawn in character cells (`CellPicture`, `CellCanvas`): `crates/beet_ui/src/render/charcell/cell_drawing.rs`
- Tables (`TableStore`, rows, partitions, wakes, a rollup to a bucket, a runtime working while its user's devices are off, record and package tables, the wire): `crates/beet_net/README.md`, "Tables"
- Documents (`DocStore`, one tree of paths over whatever backs each folder, `LoadedDocument`, `DocumentRecord`, what spills to a blob): `crates/beet_net/README.md`, "Documents"
- Records (`Record`, `RecordId`, the `Records` seam and its layers, a read's `RecordFailure`, a `Draft` until saved, a `RecordParams` binding a record to its page's query; `<Collection>`, its fields, grants and seed; `<SchemaDef>`, a shape offered by its id): `crates/beet_core/src/types/record/record.rs` + `crates/beet_net/src/store/records.rs` + `crates/beet_core/src/package/collection.rs`; a list of records and files, one row each, and the verbs a row answers (`RecordRows`, `RowMark`, `OpenRecord`, `RenameRecord`, `SaveRecordAs`, `RevertRecord`): `crates/beet_scene/src/instance/record_rows.rs` + `crates/beet_core/src/types/record/record_events.rs`; a package record's single writer (`RecordWriter`, `<ServeRecords/>`, `RecordsClient`): `crates/beet_net/src/store/record_writer.rs`; a user's records kept by the package's runtime (`kept="runtime"`, `RuntimeTableStore`, `RuntimeSync`): `crates/beet_net/README.md`, "Tables"
- Derived files (`Derivation`, `<Derive/>`, `beet check`'s stale ones): `crates/beet_net/src/store/derivation.rs` + `Provenance`'s module docs
- Secrets (the age identity, `secrets.toml`, `SecretStore`): `crates/beet_core/src/secrets/mod.rs` + `site/routes/docs/secrets.md`; a conflicted `secrets.toml`: `.agents/skills/secrets-merge`
- Programs kept on a pseudoterminal (`PtySession`, its `PtyLog`, `PtyLauncher`), a runtime's shell (`<Shell/>`, who may open one), one on a page (`<PtyView/>`), one outliving its runtime (`PtyHolder`, `--server=holder`) and any log read from a cursor (`CursorLog`): `crates/beet_net/src/pty/mod.rs` + `crates/beet_router/src/scene_routes/shell.rs` + `crates/beet_ui/src/pty_view/mod.rs` + `crates/beet_ui/src/pty_holder/mod.rs` + `crates/beet_net/src/cursor_log.rs`
- Atproto (`Pds`, spaces and their sync, the converge, `<AtprotoAccount/>`'s OAuth, a browser's user signing in with `UserSignIn`, the live test account): `crates/beet_core/src/atproto/mod.rs` + `crates/beet_net/src/atproto/mod.rs`, the site's half `crates/beet_router/src/scene_routes/atproto_sign_in.rs`; hosting accounts (`<PdsService/>`, `<ServePds/>`, `<PdsPages/>`, a person's own `<AccountVerbs/>`): `crates/beet_net/src/atproto/hosted/mod.rs`; passwords and mail (`PasswordVerifier`, `MailSender`): `crates/beet_net/src/password_verifier.rs` + `crates/beet_net/src/mail/mod.rs`; standard.site: `crates/beet_router/src/router/site/syndication/standard_site/mod.rs`, publishing a document to it: `.agents/skills/publish-document`
- A project's issues (`Issue`, `IssueTree`, each state and mistake): `crates/beet_project/README.md`
- The compiler (scene, branch and package records, `beet compile`): `crates/beet_scene/src/compile/mod.rs` + `crates/beet_core/src/package/mod.rs`; a package's folders: `crates/beet_core/src/package/folder.rs`, read and written through `crates/beet_net/src/atproto/folder_store.rs`
- What a page boots (runtime tiers, the thin runtime): `site/routes/docs/runtime-tiers.md` + `crates/beet_ui/src/render/thin/mod.rs`
- Lexicons (a tree as one atproto lexicon, `UnknownLexicon`): `crates/beet_ui/src/lexicon/mod.rs`; beet's own, generated and published (`LexiconSet`, `@ValueSchema`): `crates/beet_core/src/atproto/lexicon/mod.rs`

## Workflow

- given a plan or list of work, just do it, dont ask which to start with
- when you think you're done, reread the instructions for any you missed.
- `pgrep -f`/`pkill -f` match their own shell when the pattern is in the same command line: `pkill` kills it (exit 144) and an `until ! pgrep ..` loop never ends. Kill or wait in a command whose text lacks the pattern, or wait on the background task itself.
- A script editing "only inside tests" finds test code by the brace range of `#[cfg(..test..)] mod x { .. }`, never by the first `#[cfg(test)]`, which may mark an item long before the module.
- Beet builds against `beet_fork`, cloned beside it at its newest main: `Cargo.toml` takes its crates by path and patches two of the released ones with it, so a clone missing it or behind stops the build. `git pull` both.

## Conventions

- American spelling in code and prose: `color`, `favorite`, `behavior`.
- A name says what its value is, read with no context beside it. Never a bare preposition or stand-in (`at`, `it`, `obj`, `ctx`), nor a person relative to the reader (`mine`, `ours`, `yours`, `theirs`, `my_*`, `our_*`), which means a different holder to each reader: name the role, the glossary's where it has one (`author`, `user`, `visitor`, `member`, `owner`) or what the value does (`created`, `local`, `other`). A time names its event (`captured`, `since`, `expiry`), a place the word the codebase already uses (`place`, `position`, `offset`). Common short forms are fine (`val`, `res`, `idx`, `tmp`, `cx`, `i` in a loop).
- A verb enum says which way it faces: an instruction is an `Op`, imperative (`PatchOp::Insert`), an observation a `Change` or `Event`, the same verb past tense (`SceneChange::Inserted`); a protocol's own verbs stay at its edge (`RecordWrite::Delete`), and beet removes, never deletes.
- The person using a runtime is a user, never a viewer, even where they only look at a page (`UserTheme`, not `ViewerTheme`): `site/routes/docs/glossary.md`.
- "app" never names a beet binary, package or product: a binary is a runtime, a package a package (`site/routes/docs/glossary.md`). Bevy's `App` keeps its name wherever it is the value, `fn todo_app() -> App`, "an `App` over a store" in a doc: name a function for what it returns, never `_world` for an `App`.
- Order trait bounds and function parameters lowest to highest specificity: `'static + Send + Sync + Debug + Default + Clone + Reflect + Component`, `fn foo(world: World, entity: Entity, value: Value)`.
- prefer method chaining over if statements, but dont use `.for_each(..)`: `for child in children.iter().filter(..)` is correct.
- Prefer `use crate::prelude::*` / `use other_crate::prelude::*` over individual imports.
- Beet is cross-platform: use `fs_ext`, `env_ext` instead of `std::fs`/`std::env`, adding missing methods as needed.
- prefer `beet::prelude::cfg_if!` over attributes where appropriate
- The one canonical store a runtime runs from is the **package store**: `PackageStore` for types, `package_store` for idents, "package store" in prose (never "site"/"entry"/"app" store), one per world; every other `BlobStore` is a plain store, and a package's rows live in the `TableStore` it designates `PackageTableStore`, never world-wide: `crates/beet_net/README.md`.
- Never scatter new env vars: config flows through request params, an extractor declaring a param by taking it so `--help` documents it (`crates/beet_router/README.md`, Params). `BootstrapConfig` describes ONE process launch: read with `BootstrapConfig::get()`, construct only to launch another process (`ChildProcess::with_bootstrap`).
- Never run `cargo fmt`: `just fmt` pins the nightly `rustfmt.toml` needs and passes `--all`; bare `cargo fmt` makes a huge bogus diff.
- The format is chosen at the edge, never a `json_ext::`/`postcard::`/`toml::` call unless the format is the protocol; JSON is beet's own (`json_ext`, `Value::parse_json`, `value!`), `serde_json` only a test reference: `crates/beet_core/src/types/media/media_serde.rs`.
- `HashMap`, `HashSet`, `Instant`, `Result` etc are re-exported from `beet_core::prelude::*`, optimized for beet (cross-platform, faster non-crypto), only use others with good reason. Prefer `SmolStr` for strings likely to be small.
- A hash that leaves the process (stored, sent or compared between builds) is `digest_ext::stable_u64`, never `FixedHasher` or `DefaultHasher`: `digest_ext`'s module docs.
- Always use `bevyhow!{}`, `bevybail!{}` unless a consumer needs the error type, then `thiserror` (now no_std). Never wrap errors (`.map_err(|e| bevyhow!("{e}"))?`): `BevyError` implements `From<E: Error>`, just use `?`.
- Where a `Result` cannot be returned (component hooks, commands, async tasks), raise through `World`/`Commands`/`AsyncWorld` `::handle_command_error`, never `panic!`, `debug_assert!` or a bare `error!`; a hook reaches it via `DeferredWorld::commands()`.
- Continue `long().method().chains()` rather than storing temporaries; the `xtend.rs` blanket traits assist: `.xmap()` is `.map()` for any type, `bar(bazz).xmap(foo)` not `foo(bar(bazz))`, `.xok(foo)` not `Ok(foo)`.
- Getters/setters: `#[derive(Get,Set,SetWith)]`, never by hand, adjusting the macros for a new use case. A validated string newtype over `SmolStr` derives `StringPrimitive`, its `parse` the one way in, never a `Default` its `parse` refuses.
- Utility modules have the `_ext` suffix, are reexported as `pub mod`, and callers keep the qualifier: `async_ext::do_async_thing().await`.
- Free items: a top-level `pub fn`/`pub const`/`pub static` lives only in a `*_ext` module, a sanctioned namespace module, a `#[template]` constructor or generated code, everything else an associated item or not pub; visibility is private until needed: `.agents/skills/beet-audit-free-fns`.
- A downstream, a repository whose Cargo manifest depends on beet, follows this file and these skills. It takes the `beet` facade, never an individual crate (`#[action]` and `#[template]` expand to `beet::` paths), bevy as `beet::exports::bevy`, and tests with `#[beet::test]` and `#[cfg(test)] beet::test_main!()`. Upstream only what beet's existing model already wants, saying which concept it extends, never for a downstream's need alone.
- git: never create branches or make commits unless explicitly told to, whatever the checkout state; keep things as unstaged changes.
- never pass through bundles unnecessarily: `fn default_router(bundle: impl Bundle) -> impl Bundle` is pointless and obscures the signature
- Never create extension methods on `App`, `World`, `EntityRef`, `Commands` or their async/mut counterparts: a registration is an installer, the type or value deciding what it registers, `app.install_types::<Route>()`, `app.install(LeafletRenderer)` (`crates/beet_core/src/bevy_utils/install.rs`).
- The scene names a route, `<Route path="get" {Get}/>`, never its action, which takes captures (`#[param(path)]`) and adapts with `#[action(exchange)]`.
- Web APIs: use the rust wrappers in `beet_core::web_utils` (`AnimationFrame`, `IntervalStream`, `HtmlEventListener` are `Stream`s), never a raw `wasm-bindgen` `Closure` at the call site, since a wrapper owns its lifetime in `Drop`; add a missing one.

## Testing

- All tests use the `beet_core::testing` runner and matchers, `#[beet_core::test]` (`#[crate::test]` inside `beet_core`).
- Never test the whole workspace: name the crate, `just test-crate beet_core` (`test-crate-wasm` under deno), which runs it at its canonical feature set, and `tail` `just test-all`'s output. Hand-pick `--features` last, since each new set builds a new variant of everything above it: a run needing a feature outside the set uses its named recipe (a live or rig test has one), adds one if the run will recur, and hand-picks only for a one-off. Why a target is big: `just target-report`.
- wasm: beet cannot run doctests, so specify `--lib` or `--test`
- A native check misses wasm-only code (browser stores, Cloudflare workers): after a type change, also `cargo check -p <crate> --target wasm32-unknown-unknown --lib`, with `--features cloudflare,json,sqlite` for `beet_net`. To check its wasm tests too, add `--profile test`, never `--tests`, which also builds the native integration tests.
- for complex output use `.xpect_snapshot()`, updating with `--snap`
- unit tests belong at the bottom of the file; the need for integration tests is rare, but for an example's acceptance suite: one case over `impl SurfaceHost` run on every surface (`beet_router`'s README). A crate's integration tests are modules of its one `tests/main.rs` binary, a target of its own only for a suite that needs its own process.
- Fixtures, doctests and examples never use beet's own identity (its slogan, `beet.org`, its accounts and dids), so a rebrand greps clean: they borrow `examples/beetmania`'s, listed in its README, "The identity fixtures borrow". Only a case that really means beet (`tests/site.rs`, a live test, the `org.beet` lexicon authority) names it.
- Only test what needs testing (not accessors or builders). No `test` prefix: `adds_numbers`, not `test_adds_numbers`.
- Matchers chain: `some().long().chain().xpect_contains("foo").xnot().xpect_contains("bar")`. They never replace `.unwrap()`/`.unwrap_err()` when you just want the value.
- scene tests: `ScenePlugin::world()` (any plugin set's `world()`, ie `<(ScenePlugin, RecordPlugin)>::world()`), insert required resources, then `world.spawn_template(rsx!{ <div/> }).unwrap()`
- only test files are logged, `--log-cases` logs each case
- site docs: `cargo run -p beet-cli -- check site` lints every route after a change under `site/`.

## Debugging

- The two main causes of ECS bugs are (1) missing components: an entity lacked what a system or observer expected, and (2) incorrect traversals: a traversal assuming a structure a refactor has changed. Inspect with `world.log_component_names(entity)`.
- The `related!` and `children!` macros are *set* not *insert* instructions, clobbering any existing relations.
- **stdout is the program's answer, stderr is everything else.** Never `println!`, it is silent in wasm. Logging uses `error!`/`warn!`/`info!`/`debug!`, on stderr; `cross_log!` writes stdout and is ONLY for the answer itself (a streamed response body, a rendered result), so a one-shot pipes clean. Temp dumps: `foo.xprint()`; control-flow log points: `breakpoint!()`.
- In wasm, `app.run()` immediately returns `AppExit::Success`; use `app.run_async()` to run to completion.
- a bug found in real use (examples, `site/`) is never just fixed: isolate it, understand it and add a regression test.

## Bevy Cheatsheet

- Observers can accept closures capturing their environment, systems cannot: use input parameters, `fn example_system(foo: In<Foo>, ..)`.
- prefer `world.spawn((Parent, children![(Child, ..)]))` over a second spawn with `ChildOf`, unless the child entity needs tracking.
- A relation is named `<Role>Of`/`<Role>s` where the source is a part of its target, `<Target>Ref`/`<Target>Refs` where it uses it: `beet_core`'s `bevy_utils` module docs, "Relations".
- Formalize any remotely complex traversal as a `SystemParam` (see `card_query.rs`) or use the existing helpers (`AncestorQuery` for what applies to an entity and any inherited relation, through each `ScopeOf` up to `World::global`, `RenderTreeQuery` for a rendered tree, stepping through each `Portal`, ..); never traverse with world directly: `world.with_state::<ExampleQuery>(|example_query| ..)` or `world.run_system_once(..)`.
- A runtime or example builds in one chain, `App::new().add_plugins((.., |app: &mut App| { .. })).run()`, never `let mut app = App::new()` then loose world edits: setup is a plugin like any other. A test stepping with `app.update()` keeps the handle.
- Prefer `Populated` over `Query`, which skips the system when the query is empty; for an 'any of these queries' pattern use `.run_if(|a, b| !a.is_empty() || !b.is_empty())`.
- A `#[template]` is a constructor returning `impl Bundle` (or `()` for effects, or `Result<impl Bundle>`), not a UI-only thing; `#[template(system)]` takes `SystemParam`s and does arbitrary ECS work at build time. Prefer a `<ExampleThing/>` template over a reflect-marker + `On<Insert<Marker>>` observer: it expands away at build, leaving no component to re-fire on scene reload.
- Component hooks: `#[component(on_add = ...)]` accepts a call yielding a closure: use the constructors in `beet_core::bevy_utils::hook_ext`, `observe(example_observer)` for observers watching the entity, `entity_hook(|entity| ..)` for `EntityCommands` work.
- A command aimed at an entity another task may despawn (a server's connections) must tolerate its absence: `try_insert`, `try_remove`, `try_trigger_target`. Since `EntityWorldMut::despawn` flushes the queue after removing the entity, an observer's deferred command often lands on a gone target and panics.

## BSX Cheatsheet

Read `crates/beet_scene/src/formats/bsx/mod.rs` before authoring BSX. The rules every session needs:

- **Every entity is authored under the tag of the type it most *is***, its head, never a `<div>` carrying it in a spread: `<Route path="deploy" {ExchangeSequence}>`. A `{Spread}` rides on it, `<Entity>` is headless.
- **A `bx:` directive is sugar for explicit BSX**, rewritten with no world as a document lowers; a bare attribute or tag means what HTML means.
- **Features remove components, never entities, unless the node is an effect**: an unregistered tag or spread is held in `Unregistered`, `bx:cfg` the one exclusion.
- **A value has one spelling**, never braced, `{..}` is a struct: `min=1 tags=["a"] value=$record:x`.
- **Another document is an `Instance`, by path**: `<Instance document="Card.bsx" props={title:"Hi"}/>`.
- A `Router` is a **url space** owning its own `RouteTree`: resolve with `RouteTree::of`, not `entity.get::<RouteTree>()`.
