# beet_action

Functions as entities.

An [`Action`] component turns an entity into a function: `call` runs its handler with an input and awaits the output. Control-flow nodes like [`Sequence`] are just actions that call their children, so behavior trees, state machines and utility AI are all built from the same primitive.

An entity holds **at most one** action, and [`ActionMeta`] describes it: `Action` is the only producer of that descriptor (`ActionMeta` is immutable, so every change is an insert consumers can observe), and a second action with a different handler raises rather than silently taking the slot. Resolution is self-only, so `entity.call::<In, Out>(input)` never wanders into a relationship: it takes the entity's canonical `Action<In, Out>`, else an [`ActionOverload<In, Out>`] adapting that canonical action to another signature. `ActionMeta::matches::<In, Out>()` is the one matching predicate, used by call resolution, [`Sequence`] child validation, and the downward child selector. `ActionOf` / `Actions` name the entity an action acts on and nothing else, an inherited relation resolved by `ActionOfQuery`: an action acts on the nearest `ActionOf`'s target at or above it, else its tree's root, and an `ActionOf` on its own entity keeps a wrapped subtree acting on that entity.

A provider (a component that `#[require]`s an action, ie `ContinueRun`, [`RunningSet`], every `#[action]` component) guards its slot with `#[component(on_add = Action::<In, Out>::assert_provider::<Self>)]`, since `#[require]` silently yields to a colocated explicit component. A component declaring an `on_add` of its own keeps it: bevy allows one hook per event and silently takes the last, so the macro runs the author's first inside the one hook it generates (see Params below). Middleware (a `Next` in its input) claims no slot at all: it pushes onto the host's `MiddlewareList`.

```rust
# use beet_core::prelude::*;
# use beet_action::prelude::*;
# async fn run() -> Result {
// spawn actions as components, then call the entity
let outcome = AsyncPlugin::world()
	.spawn((Sequence::new(), children![
		Log::new("hello"),
		Log::new("world"),
	]))
	.call::<(), Outcome>(())
	.await?;
# Ok(()) }
```

The `#[action]` macro produces an action from a plain function in one of three flavors:

- `#[action(pure)]` runs synchronously with no world access. Fast.
- `#[action]` is a Bevy system: it takes its input as `In<T>` and may use any system param.
- `async fn` with `#[action]` gets async world access, so a handler can `await` other actions, IO or timers.

```rust,ignore
// pure: input in, output out
#[action(pure)]
#[derive(Component)]
fn Add(cx: ActionContext<(i32, i32)>) -> i32 { cx.0 + cx.1 }

// system: world access via system params
#[action]
fn CountNames(_cx: In<()>, names: Query<&Name>) -> usize { names.iter().count() }

// async: await other actions, IO or timers
#[action]
#[derive(Component)]
async fn Greet(cx: ActionContext<String>) -> String {
	format!("Hello, {}!", cx.value())
}
```

## Fields: one type per action

A `#[field]` parameter becomes a field on the emitted struct, sharing its grammar with `#[template]`'s `#[prop]`, so an action needing per-entity config is one type rather than a data component plus a handler twin:

```rust,ignore
#[action]
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
async fn RepeatTimes<Input = (), Output = ()>(
	/// Maximum number of iterations.
	#[field]
	total_times: u32,
	cx: ActionContext<Input>,
) -> Result<Outcome<Input, Output>>
where
	Input: 'static + Send + Sync,
	Output: 'static + Send + Sync,
{
	// `total_times` is bound before the body runs
}
```

Fields are read **live off the caller** at call time, so a value edited between calls is observed and a missing component is a loud error naming the type — never a silent default. Each flavor reads them its own way: an async action clones `Self` off the caller, a system action gains a `Query<&Self>` (`&mut Self` when any field is `#[field(mut)]`) beside the author's system params, and a pure action lowers that plumbing to a system, since a pure body cannot reach the world.

The grammar, in full:

- bare `#[field]` — optional, defaults by type
- `#[field(default = expr)]` — optional, defaults to `expr`, forcing a generated `Default`
- an `Option<T>` field — optional, defaults to `None`
- `#[field(required)]` — stored as `Option<T>`, validated at call time, erroring by field name, and bound as `T` in the body
- `#[field(mut)]` — a mutable binding, so the body edits its own config in place
- `#[field(no_clone)]` — declared on the struct but never bound, for a value too expensive to clone per call; the body reads it through `cx.caller` instead
- a visibility (`#[field(pub(crate))]`, `#[field(pub(in path))]`) — narrows the field, which is otherwise `pub` so a cross-module `rsx!` patch can write it; an `rsx!` patch assigns only the fields it writes, so a narrowed field never blocks authoring the others

`into_action` detaches the action from any entity, so it freezes the field values at conversion — including a system action, whose frozen values ride in as system *input* rather than in a closure, since bevy refuses to cache a non-ZST system. Middleware is the one exception: its component stays on the route it wraps or a router above it, so it keeps the live-fetching wrapper, reading the nearest at or above the caller. A `#[field(mut)]` action emits no `IntoAction` at all, since a detached action has nothing to write back to; `mut` on an `async fn` is a compile error, because mutable component access cannot cross an await (do it at a sync point with `cx.caller.get_mut`).

The macro emits no constructors: where `Foo::new(..)` earns its keep, write a plain `impl` block beside the action. A generic action gains a `pub _marker: PhantomData<fn() -> T>` field and a perfect-derive `Clone`, so its type params are never spuriously bounded.

Metadata needs no declaration either. A macro cannot test a trait bound, so [`MaybeTyped`] probes `Self`, `In` and `Out` where the call is written and [`ActionMeta`] takes whatever came back: a doc description from a reflecting handler, a schema from a reflecting input or output. An action whose input is a `Request` and a generic one whose own type is not `Typed` both simply get less, with nothing to spell.

Hand-written pairs remain permitted — the merge removes the *forced* two-type pattern, not the ability to write a provider. One in the tree keeps its own and says why: `BuildWasm`, whose fields are a patch base the request writes over through reflect rather than values bound once per call.

## Params: declare by taking

An action reads request params by taking them in its signature, and that one statement is also their declaration, so nothing is declared in one place and read in another. A `#[param]` argument takes one param, a field of a hidden `{Action}Params` struct: its doc comment is its `--help` description, `short = 'x'` its short alias (`-x`), and its type alone says whether it is required. A `Params<T>` argument takes every field of a `Reflect` group, a nested struct a dotted group (`--markdown.frontmatter`) unless marked `#[reflect(@ParamOptions::flatten())]`, named only when more than one extractor takes it, and `AnyParams` every param the request carries, so a strict url space refuses nothing on its route. All are parsed off the request before the body runs:

```rust,ignore
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
async fn Audit(
	/// The zone audited.
	#[param(path)]
	zone: SmolStr,
	/// Repair what the audit finds.
	#[param(short = 'f')]
	fix: bool,
	entry: Params<EntryParams>,
) -> Result<String> {
	// `zone`, `fix` and `entry` are bound before the body runs
}
```

A param's type, an argument's or a group field's alike, says how it is read. A name is snake case, its flag the same in kebab case (`out_dir` is `--out-dir`), and a value parses through its type's `LiteralParser`, the table markup attributes use, so a param is typed as what it is (`StoreUri`, `Duration`, `Timestamp`, a unit enum by its variant):

| type | absent | present |
| --- | --- | --- |
| `bool` | `false` | `--fix`, or `=true`/`=false` |
| `Option<T>` | `None` | `--key=value`, the last one winning |
| `Vec<T>` | empty | repeated, `--tag=a --tag=b`, or whole, `--tag=["a","b"]` |
| any other `T` | the caller's `400` | `--key=value`, the last one winning |

A default that is not "absent" is the body's: take `width: Option<u32>` and read `width.unwrap_or(1280)`. A group needs no `Default`, the read supplying every field. A preset markup authors and flags override field by field is declared by hook, `#[component(on_add = RouteParams::declare::<Self, BuildWasm>)]`, and read with `cx.input.apply_params(&mut preset)?`, which touches only the flags present.

A `#[param(path)]` argument is a **path param**, positional rather than a flag: it reads a capture of the route's path, named by its ident in kebab case, and its type alone says which segment captures it. `rest` hands the body every trailing segment joined by `/` as one value, ie a file or a url:

| argument | segment | the body binds |
| --- | --- | --- |
| `#[param(path)] name: T` | `:name` | one segment, parsed as `T` |
| `#[param(path)] name: Option<T>` | `:name?` | one segment, or `None` |
| `#[param(path)] name: Vec<T>` | `*name` | one or more segments, each parsed as `T` |
| `#[param(path)] name: Option<Vec<T>>` | `*name?` | zero or more segments |
| `#[param(path, rest)] name: T` | `*name` | one or more segments joined by `/`, parsed as one `T` |
| `#[param(path, rest)] name: Option<T>` | `*name?` | the same, or `None` when there are none |

An action names its inputs and never its place: the scene mounts it, `<Route path="audit" {Audit}/>`, and its path params follow the route's own segments in argument order, here `audit/:zone`. A greedy one ends the pattern, so it comes last, and an optional one is followed by none that is required, both compile errors otherwise.

`#[action(exchange)]` adapts a typed action, ie `RequestParts -> String`, to the request and response a router dispatches. A `Request -> Response` action needs no adapter, so `exchange` on one is a compile error.

The scope is inferred from the input: a plain action declares into `RouteParams`, read by the route it sits on, and middleware (a `Next` in its input) into `SubtreeParams`, read by every route beneath it. An action taking params returns `Result`, since a bad param is the caller's `400`, raised through `?` ahead of the body, and its input is a request (`Request` or `RequestParts`, alone or beside a `Next`), the `RequestParts` when it names none. A missing `Result` is a compile error, as is a param on an action without `#[derive(Component)]`, whose hook does the declaring.

Bevy keeps one `on_add` per component, so the macro emits one generated hook, an associated fn so `Self` and a generic action's type params stay in scope, running in order the author's own `on_add` (taken out of their `#[component(..)]`), the params declaration, the exchange declaration and the provider guard. The exchange declaration is the adapter's: an `#[action(exchange)]` converts its request through `FromRequest` and its output through `IntoResponseWithRequestParts`, and each conversion declares what it reads, so a route answering a `PageRequest` takes the render params without naming them. The model, the collector, the strict refusal and `--help` are `beet_router`'s README, Params.

## Groups: the same steps, forwards or backwards

A [`Sequence`] runs its children. A [`RunGroup`] runs a `Group`'s `Members`, which is the same idea with the steps enrolled by reference rather than by nesting, so a step is authored where it belongs and still runs where it is needed. Nesting flattens: a member that is itself a group contributes its own members in place, under its own `BypassErrors`.

Direction belongs to the RUN, never to the group. A group carries no direction flag, so "a reverse group inside a forward run" is inexpressible; `RunGroup { reverse: true }` runs the flattened list backwards, and that is the one place in the system where "a teardown is a convergence order read the other way" is written down. A group is therefore always authored in convergence order, teardown groups included.

`continue_on_failure` runs every member regardless and reports the collected failures at the end. A failing member takes the threaded input with it, so a continuing run resumes from a fresh `Default` one: it is a teardown mode, where every step resolves what it needs from the world, not a mode for a run that threads meaning through its input.

## Long-running work: facets

A long-running **facet** is one closure plus its selection, contributed to its entity's [`RunningSet`] from the facet component's `on_add` via `RunningSet::add(entity, label, select, func)`. `func` IS the facet: it starts the work, holds it open across a shutdown receiver, then tears it down. There is no stop action anywhere, stopping is signalling: removing the parked `Running` (interrupt, reload, despawn) signals every live facet.

The set owns the entity's single parked action: calling it parks a `Running<Out>`, fires `StartRunning<In>` for observers, then drives every facet the start's `select` accepted concurrently under one local task. A facet that errors signals the survivors, awaits their teardown and fails the parked call with the collapsed errors; a start no facet selected fails it loudly naming every declared label. Both failures are opt-out through [`BypassRunningErrors`], which logs and degrades instead, still failing the call once nothing is left alive.

Servers (`HttpServer`, `CliServer`, `TuiServer`, ...) are just facets, with no exceptions: see `beet_net` for the server topology and the lifecycle verbs (`CallOnReady`, `CallOnStart`) that call these actions. A behavior a load runs with no process answer, ie a windowed scene's endless `Repeat`, takes `RunOnReady`, the load verb that writes no exit and the gate (`LoadGate`) `CallOnReady` shares.

## Time: the run clock

A run keeps time by its clock alone: it reads it (`ClockQuery`'s `now` and `delta`), waits on it and measures from the instant it started on it (`ClockQuery::since_started`). Bevy's `Time` is read, among runs, only as the global clock's feed, while a system that is no run, ie physics, keeps it.

A run waits on its [`RunClock`], the nearest at or above it, else the global entity's, by parking with a [`RunWake`], never by sleeping, so a picture's own clock pauses or speeds everything beneath it, and a bake runs the same actions on a clock jumping from wake to wake ([`EndInDuration`] is one). A clock holds still until the work its wakes set off has settled ([`ActionCalls::is_settled`]), so a run following another starts the instant the first ended. The `run_clock` module docs hold the whole model.

A [`CallTrace`] above a run reports each call beneath it as it begins and ends on its clock, a [`TracedCall`] triggered on the trace, which is how a bake records every call a run makes. A world with no trace pays one read per call and triggers nothing.

## Stopping work: a dropped future

Stopping work is one idea, a dropped future, as it already is for every other task in beet (an [`AsyncTask`] cancels on drop). The future of `entity.call(..)` owns the work it asked for: dropped before it resolves, it cancels the call's [`CancelToken`], the callee's task for that call ends at its next await, and so do the calls that task was awaiting, so a `timeout` around a call, a [`Race`] or a failing [`Parallel`] stops what it gave up on. A stopped call's awaiting caller, if any, reads [`ControlFlowError::Interrupted`].

Each async call in flight is its own entry in the callee's [`ActionCalls`], held apart from the entity's other tasks ([`EntityTasks`], ie a server's connections), and a despawn ends both. A parked [`Running`] is a call in flight too, registered there by type, and its caller leaving interrupts it as it ends an async call, so a race's parked loser never stays running. A call made with a handler of its own, `commands.entity(entity).call(input, OutHandler::default())`, has no caller to leave, so it runs until it resolves or is stopped from above: that is how work outlives whoever started it, ie `CallOnStart`'s behavior.

Stopping a subtree takes one of three scopes, each queued on the entity whose descendants should stop, the entity itself left alone:

| stops | leaves | way in |
| --- | --- | --- |
| actions | other tasks | `InterruptRun::new()` |
| other tasks | actions | `StopTasks` |
| both | nothing | `InterruptRun::all()` |

[`NoInterrupt`] on a descendant keeps its actions running through either `InterruptRun`.

### The drop guard pattern

A stopped future is dropped at its next await and never resumed, so nothing after that await runs. An action owning state a stopped future would strand, ie a flag set while it works or a claim on a shared resource, tidies it in a guard's `Drop`, which runs whether the action finishes or is stopped:

```rust
# use beet_core::prelude::*;
# use beet_action::prelude::*;
/// Clears the flag however its action ends.
struct Busy(Store<bool>);

impl Drop for Busy {
	fn drop(&mut self) { self.0.set(false); }
}

fn work(busy: Store<bool>) -> Action<(), Outcome> {
	Action::new_async(move |_: ActionContext| async move {
		busy.set(true);
		let _busy = Busy(busy);
		// stopped here, `_busy` still drops and clears the flag
		time_ext::sleep_millis(50).await;
		Outcome::PASS.xok::<BevyError>()
	})
}
```

## Scripts and the world bridge

A script takes one shape in a scene: an entity carrying `RunScript` (`beet_core`), its program the concatenation of its own `Value` and every descendant's, depth first, self first, stopping at a descendant carrying its own `RunScript`. A javascript document is one such entity with its source as its `Value`. In markup a script beet runs is HTML's `<script>` marked `bx:run`, run by beet rather than by the browser on load, its body the source by HTML's own raw text rule and its grant a sibling spread (`<script bx:run {ScriptConfig{..}}>`); a bare inline `<script>` doesn't compile, and `<script src="..">` is a script file, run by the browser alone. An event handler is `<script bx:event:click>` as a child of the element it answers for (`OnEvent` requires `RunScript`), which is what `bx:event:click` is sugar for. With scripting built in every `RunScript` requires `OutcomeScript`, the behavior-tree leaf.

A `Script` is the program as a value, transforming `Input` into `Output`: what `ScriptAction` reads an entity's source into per call, and what a domain action runs directly. It holds a program, not an engine: the backend is chosen at compile time from the target and the `quickjs` feature, and a build with no usable backend errors when run rather than silently degrading. A browser build without `quickjs` runs a script in a worker inside a sandboxed frame, whose policy fetches nothing (`ScriptSandbox`, its docs naming each wall). The frame's document is one every router answers (beet_router), under a policy of its own, and inline in a world with no router, where a page whose own `Content-Security-Policy` forbids `eval` or inline script never starts it.

Every script is an *arrow function body*, so `await` is legal anywhere and the body answers the way an arrow does: a body whose trimmed source starts with `{` is a block and answers with `return`, any other body is an expression and answers with its own value. Being JavaScript's own rule, it comes with JavaScript's own workaround, an object literal is parenthesised: `({ name: "ada" })`. What the body answers is deserialized into `Output`; a `()` output discards it, and a typed output that never arrives is an error naming the body's shape.

`Script` is the program and its sibling `ScriptConfig` is the envelope: `world` and `console` (whether each global is installed at all), `read`/`write` (what the world bridge will address on the script's behalf) and `limits` (time, memory and interpreter stack, each host-realm backend documenting whichever it cannot enforce, which in a browser is memory and stack). The config is non-generic, so a policy can be stamped or audited without knowing the script's types, and an absent sibling is the default: everything on, open filters. A withheld global is simply not installed, so touching it throws an ordinary catchable `ReferenceError`: "pure" is not a mode, it is `world: false`.

Every `world` method is *served live*: the script sends one call and awaits a promise, the host performs the operation against the world and answers, and that reply settles the promise. So a read returns current state, a write lands immediately and in order, `world.spawn` resolves to a real entity id the next line can use, and a refused call rejects where it was made, catchable in the script.

Every backend serves through one `WorldBridge`, and every operation is async: it takes exclusive world access for as long as it needs and gives it back, so a step that is legitimately asynchronous (a schema asking something beyond the world before it will accept a value) runs with nothing held. `WorldRead` and `WorldWrite` are the synchronous `&mut World` halves those sections call. The embedded engine runs its whole evaluation in a local task, because its runtime is `!Send` and an `#[action]` future is not; the result comes back over a oneshot. A script making a dozen calls still settles inside one sync point, so `<Repeat>` over a `<script bx:run>` is a tick, not a call per frame.

The wire is beet's `Value`, not JSON, in both directions and at the reflect boundary: `ValueSerializer`/`ValueDeserializer` are real serde data formats, so a registered component crosses without a JSON hop and a runtime one carries what it holds. The transport encoding is unchanged, since every backend is a JavaScript host.

`Script` installs no action of its own, so a domain action can run one without fighting over the entity's `ActionMeta`. The markers are what make a script entity callable: `OutcomeScript` (required by every `RunScript`) is the behavior-tree leaf, so `<Repeat>` over it is a ticking dynamic system; `ExchangeScript` (and its `<ScriptRoute path=".." script=".."/>` template, in beet_router) is the same script serving a route, handed the request as `input` and answering with what it returned, a string as plain text and anything else as JSON. Both address components by def id (or a registered one's short type path) and both take a sibling `ScriptConfig` spread.

A `DrawingScript` is a pure `Script` with one contract every drawing shares, documented on the type: a classic script defining one global, called with `input = { props, ...resources }`, answering text or files by path, or any value (`DrawingScript::answer`). `ScriptDerivation` (beet_router) writes the files one draws into a store, `ScriptPicture` (beet_ui) shows the svg one draws of its document's props, and `ScriptRecord` (beet_ui) makes its entity's record the value one answers.

The `read`/`write` halves of a config are `GlobFilter`s, open by default. A component passes a filter if any of its names matches an include and none matches an exclude, so `"Name"` reaches the canonical `org.beet.vnd.bevyecs#name` while `exclude:["com.example.secrets#*"]` cannot be sidestepped by spelling it the other way. Independent of any filter, the bridge refuses writes to `ScriptConfig` itself, to the script carriers and to a script's source, so a script can never widen its own grant or rewrite what runs next, toggles and limits included. Enforcement is host-side at the bridge, per call; only the two toggles and the limits ever cross the wire to a backend.

`<DynamicComponent name="com.example.guestbook#visits" schema="u64"/>` mints a component type with no rust definition behind it, holding a `Value`, whatever a document field can hold, so a scene adds vocabulary the engine never shipped and a script reads and writes it exactly as it does a registered one. The `schema` is a `ValueSchema` and defaults to `Any`, which accepts anything; declare one and every write is validated before it reaches the component's storage, so a rejection reaches the script as the same catchable error a refusal is. The markup form is the kind (`"u64"`, `"bytes"`, ..) or a JSON Schema object; anything richer is a rust expression. The name is the identity, a def id with a fragment, so a second declaration carrying a *different* schema is an error rather than a last writer. Declared in a package's entry, the type is one its documents write in their frontmatter, `Visits = 3` for `com.example.guestbook#visits`, checked as the package compiles and read by every listing.

Because a schema can coerce, a script can hold bytes: JSON has no byte type, so they cross as a list of numbers and a `bytes` schema restores the type at the destination, the way every other coercion in beet works. `world.schema` therefore answers a runtime component with its declaration, which is a contract, where a registered component still gets a shallow `TypeInfo` sketch, which is a courtesy.

The `world` JavaScript is one shared source every backend splices, naming one host hook per direction which the embedded engine and each host realm install their own way, so the transports cannot drift.

[`Action`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Action.html
[`Sequence`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Sequence.html
[`ActionMeta`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.ActionMeta.html
[`ActionOverload<In, Out>`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.ActionOverload.html
[`RunningSet`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.RunningSet.html
[`MaybeTyped`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.MaybeTyped.html
[`RunGroup`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.RunGroup.html
[`BypassRunningErrors`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.BypassRunningErrors.html
[`RunClock`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.RunClock.html
[`RunWake`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.RunWake.html
[`EndInDuration`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.EndInDuration.html
[`ActionCalls::is_settled`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.ActionCalls.html#method.is_settled
[`CallTrace`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.CallTrace.html
[`TracedCall`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.TracedCall.html
[`AsyncTask`]: https://docs.rs/beet_core/latest/beet_core/bevy_utils/struct.AsyncTask.html
[`CancelToken`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.CancelToken.html
[`Race`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Race.html
[`Parallel`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Parallel.html
[`ControlFlowError::Interrupted`]: https://docs.rs/beet_action/latest/beet_action/prelude/enum.ControlFlowError.html#variant.Interrupted
[`ActionCalls`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.ActionCalls.html
[`EntityTasks`]: https://docs.rs/beet_core/latest/beet_core/bevy_utils/struct.EntityTasks.html
[`Running`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.Running.html
[`NoInterrupt`]: https://docs.rs/beet_action/latest/beet_action/prelude/struct.NoInterrupt.html
