# Changelog

## 0.0.9

- Installs from crates.io, where 0.0.8 and 0.0.9-rc.1 were published without a file they need and never compile.
- Moves to Bevy 0.20. `beet_action` provides async actions as entities, including control flow for behaviors and workflows.
- Adds `beet_scene` for loading BSX and other documents as scenes, and compiling package branches to scene and package records.
- Makes `beet-cli` a runtime for data-driven entries. An entry declares its own commands, routes, and servers instead of relying on commands built into the binary.
- Adds `beet_ui` for rendering entity trees to HTML, the browser DOM, and character-cell terminals.
- Adds ATProto package records and storage, OpenTofu infrastructure declarations, and stored threads for people and agents.
- Adds `beet_vector` for animated vector pictures, `beet_av` for audio devices and speech, `beet_browser` for a package as a browser extension, and `beet_project` for a project's work as documents.

Crates of 0.0.8 that are gone:

| 0.0.8 | now |
| --- | --- |
| `beet_flow` | `beet_action` |
| `beet_rsx`, `beet_rsx_combinator`, `beet_dom`, `beet_design` | `beet_ui` |
| `beet_parse`, `beet_build` | `beet_scene` |
| `beet_agent` | `beet_thread` |
| `beet_examples` | `beet_extra` |

## 0.0.8

### `beet_flow`
- `BeetFlowPlugin` -> `ControlFlowPlugin`
- Reverted global action observers, classic case of juice-not-worth-squeeze. For a small spawn perf gain, having the same tree operate on different agents introduced a great deal of complexity. Actions now operate on a single agent, by default the root entity, bringing back per-node state and the refreshing simplicy we bevy devs cant seem to get enough of.

## 0.0.7

### `beet_flow`

Bevy had an [`Event Overhaul`] in 0.17 so naturally a lot has shifted around in this release, I've used the opportunity to dramatically simplify the api.

#### [`AgentQuery`]

The introduction of global observers led to a mess of tracking the `origin` (now referred to as `agent`) through `OnRun`, `Running` and `OnResult` calls, leading to dreadfully complex triggering. Tracking the `origin` is now done through an `AgentQuery`, see its documentation for more details.

####  [`GetOutcome`] / [`Outcome`]

`OnRun` / `OnResult` has been refactored to better suit the direction of events in bevy, now with a request/response `Foo` / `GetFoo` convention. `GetOutcome` is longer to type than `Run` but clearly defines the relationship with `Outcome` and is much easier to grep in the codebase. Likewise we now have `GetScore` / `Score`.

#### Removed: Global Observers

I still think this pattern may be useful if you have >1000 entities frequently added and removed, although in that case something like a pool might be more effective. However the juice aint worth the squeeze for the 90% of other cases, removing this makes tha api a lot simpler to reason about. Also there is no reason for this pattern to be built in, just add a `Run` global observer.


### `beet_net`

- Added support for Sockets/SSE.
- DynamoDB Integration
- Basic analytics

### `beet_rsx`
- Print to pdf helpers
- Template refactor, prep for bevy 0.18

### `beet_dom`
- Webdriver BiDi
- Pdf exports


## 0.0.6

Added web related crates.


## 0.0.5

### `beet_flow`

#### Global Observers

Beet is going global! Using global action observers provides several performance and usability improvements:
- 5x faster action spawning/despawning
- `OnRun` now carries the action that triggered it and what im calling `origin`, aka agent. I'm avoiding using that term because `beet_flow` is a general purpose control flow library.
> Warning! if you were relying on `trigger.entity()` in an `OnRun` observer, that will now point to the global observer, instead use `trigger.action`


#### Automatic Action Adding

Both as a usability improvement and to facilitate global observer spawning, the `#[action]` macro
now creates global observers in the `on_add` component hook. This means that `#[systems]` and `#[global_observers]` attributes are deprecated as we no longer have access to `App`, please add them like you would in vanilla bevy.

### Changed
- `ParallelFlow` now awaits all child results before returning, if any fail it will fail immediately.

- The `Flow` prefix has been replaced by [ActionTag], used as a convention in the docs:
	```rust
	/// Does cool stuff
	/// ## Tags:
	/// - [`ControlFlow`](ActionTag::ControlFlow)
	/// - [`LongRunning`](ActionTag::LongRunning)
	/// ## Example
	/// ...
	struct MyAction;
	```

### Removed
- `ActionPlugin`: observers now automatically added
- `TargetEntity`: Use `OnRun::origin`
- `RootIsTargetEntity`: Use `OnRun::origin`
- `DynamicRootIsTargetEntity`: Use `OnRun::origin`
