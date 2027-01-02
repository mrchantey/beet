# Changelog

## 0.0.9

This is a release candidate, `0.0.9-rc.2`, which cargo only takes where asked for by name. Until 0.0.9 itself is out, a link to the docs of a crate that already had a 0.0.8, ie `https://docs.rs/beet_net`, opens a page saying 0.0.8 failed to build. The candidate's docs are at `https://docs.rs/beet_net/0.0.9-rc.2`.

- Installs from crates.io, where 0.0.8 and 0.0.9-rc.1 were published without a file they need and never compile.
- Moves to Bevy 0.20. `beet_action` provides async actions as entities, including control flow for behaviors and workflows.
- Adds `beet_scene` for loading BSX and other documents as scenes, and compiling package branches to scene and package records.
- Makes `beet-cli` a runtime for data-driven entries. An entry declares its own commands, routes, and servers instead of relying on commands built into the binary.
- Adds `beet_ui` for rendering entity trees to HTML, the browser DOM, and character-cell terminals.
- Adds ATProto package records and storage, OpenTofu infrastructure declarations, and stored threads for people and agents.
- Adds `beet_vector` for animated vector pictures, `beet_av` for audio devices and speech, `beet_browser` for a package as a browser extension, and `beet_project` for a project's work as documents.

What to change depends on where you come from, [a program on 0.0.8](#coming-from-008) or [a project made on a nightly](#coming-from-a-nightly).

### Coming from 0.0.8

Nearly every crate was rewritten, so expect to port a program rather than update it. Most tools no longer need a program of their own: they are a `main.bsx` that the `beet` command runs. Almost none of 0.0.8's docs built on docs.rs, so to look up an old name read 0.0.7's, the nearest there are, ie `https://docs.rs/beet_net/0.0.7`.

| 0.0.8 crate | now |
| --- | --- |
| `beet_flow` | `beet_action` |
| `beet_rsx`, `beet_rsx_combinator`, `beet_dom`, `beet_design` | `beet_ui` |
| `beet_parse`, `beet_build` | `beet_scene` |
| `beet_agent` | `beet_thread` |
| `beet_examples` | `beet_extra` |

| what it was | what to write now | what you saved |
| --- | --- | --- |
| A behavior started by `.trigger_target(GetOutcome)` | Call it and await the answer, `entity.call::<(), Outcome>(())`. `Sequence` is `Sequence::new()`, and `EndWith(Outcome::Pass)` is `EndWith::new(Outcome::PASS)` | nothing saved |
| An action as an observer of `On<GetOutcome>` | A function marked `#[action]` that returns an `Outcome`, `async` where it waits. `LogOnRun` is `Log` | nothing saved |
| `ControlFlowPlugin` and `DebugFlowPlugin` | `ActionPlugin`, or `BeetPlugins` for everything | nothing saved |
| `signal(0)` in a page | A field of a document, `FieldRef::new("count").with_init(0)`. Text in `rsx!` is quoted | nothing saved |
| `HttpRouter` holding `EndpointBuilder::get().with_path("foo")` | `Router` holding `route::exchange("foo", MyAction)`, or in markup `<Router>` holding `<Route path="foo" {MyAction}/>`. A route answers by an action: `route::new` with markup or a value alone is `Not found` | nothing saved |
| A server answering by an observer of `On<Insert, Request>` | An action from `Request` to `Response`, a child of `HttpServer` | nothing saved |
| Pages turned into Rust by `beet_build` | Nothing is generated: `<RoutesFolder src="routes"/>` serves the files as they are | your files stay yours |
| `Bucket` over an `FsBucketProvider`, `S3Provider` or `InMemoryProvider` | `BlobStore` over an `FsStore`, `S3Store` or `InMemoryBlobStore`, ie `BlobStore::new(FsStore::new(AbsPath::new("buckets/notes")?))`, an `FsStore` taking no plain string | read as it is: open an `FsStore` at the folder of the bucket, `<root>/<bucket>` |
| `bucket.list()` and `bucket.get(&RoutePath::new("a.txt"))` | `store.list()` and `store.get(&FwdPath::new("a.txt")?)`. `ListBlobs` is the same as an action, over the store above it | not touched |
| `TableStore<T>`, a JSON file for each row or a DynamoDB table | `TableStore`, over a `JsonTableStore`, `SqliteStore` or `DynamoStore` | **not read as rows.** A file is still plain JSON, so read it and write the row again, and the same for what DynamoDB holds |
| `OpenAiAgent`, `GeminiAgent` and `OllamaAgent` | `<Actor kind="Agent" {ModelStreamer{provider:OpenAi}}/>` in a `<Thread>` | nothing saved |
| The commands built into `beet` | The routes of your own `main.bsx`. Run `beet --help` beside it to see them | nothing saved |

### Coming from a nightly

Made on the nightly of 31 December or an earlier one, a project that keeps records opens on 0.0.9 with every record as it was, and the nightly still opens it afterwards. Copy the project's folder first all the same. Most of what has to change in your own files is named as they load, with the line, and one page that doesn't compile leaves the others served.

**What you saved**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| A conversation was rows in the table store around it | It is a folder of documents: declare `<DocFolder path="threads" store=$entity:threads read="members"/>`, its `store` naming yours, and `MountThreadStore{path:"threads"}` on the thread. `read` says who sees it, nobody but whoever runs it where left out | **there, and never shown again**, which nothing says. A conversation begins anew, the old one's rows left where they were |
| A partition with a capital letter in its name, ie `Notes`, was kept in `Notes.db` or `Notes.json` | Stop the runtime and rename its file before starting 0.0.9, each capital as `%` and its code: `%4Eotes.db`. Rename what has `-wal` or `-shm` after its name too | **there, and not shown until renamed**, and nothing says so |
| A store kept its rows at the package's root, among its files | Give it a folder of its own, ie `<FsStore path=".records" {JsonTableStore}/>` | refused as it loads and not touched: move its `.json` files into that folder |
| A record made over the records route could leave out a required field | Send the field. It is refused without | records already saved are read as they are |

**While it runs**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| A page or a script changed beside a running server showed at once, and brought every other changed file with it | Start it with `--watch`. Without it the server goes on with the files it started with, and says how many wait | shown at once as before |
| A field renamed or taken out of a list, or a word of it taken out, left the entries saved before it behind without a word | Nothing. A server of your own folder says at each start how many entries no longer fit which field, and `beet check` does for entries kept on that machine. [How to change what a list keeps](https://github.com/mrchantey/beet/blob/main/site/routes/docs/how-to/change-a-list.md) puts them right | not touched |

**Who may read what**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| A page asked for over http could hold records its reader may not read | Nothing. Where a list meant for everybody now shows empty, its collection wants `read="anyone"` | not touched |
| A list with `read="members"` refuses its own members too, as it did on the nightly | Name the account the list belongs to on what serves it, `<CallOnReady {(HttpServer, AccountRef($entity:office))}>`, as [Who a list is for](https://github.com/mrchantey/beet/blob/main/site/routes/docs/scenes.md#who-a-list-is-for) shows whole | not touched |
| `read="author"` listed nothing | Nothing. It lists the records whoever asks made | not touched |

**Pages that no longer compile**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| An `<EnumField>` or a number in a `<Collection>`, or in the document its `fields` names, with no `default` was saved as its first word or 0 when nobody filled it in | Write `required` on it, or the value to save as its `default`, ie `default="annoying"` or `default=0`, which is what it did. Until then the whole project doesn't start, and the message names the field | not touched |
| A `required` field inside a `<GroupField>` of a list could be left out | Send it. An entry without it is refused | not touched |
| A tag left open, or a closing tag of nothing | Close each tag by its own name, and each `<!--` with `-->` | not touched |
| An inline `<script>`, an `onclick` or any other `on*`, a `srcdoc` or a `javascript:` address | `bx:event:click=".."` for an event, `<script bx:run>` to run one in the sandbox, or `<script src="/scripts/tree.js">` for a file of your package | the same in a record is left out of the page, and the record is not touched |
| `<script src="https://example.org/tree.js">` with nothing else said | Name the site on its router, `<Router {AllowedHosts{hosts:["example.org"]}}>`. Until then the whole project doesn't start | not touched |
| `visibility = "draft"` | `draft = true`, above any `[table]`. `"unlisted"` is as it was | not touched |
| `authors = ["Ada"]` | `byline = "Ada"`, or `authors = ["actors/ada.md"]`, a document with an `[Actor]` table | not touched |
| `<AtprotoAccount handle=".." did=".." display_name=".."/>` | `<AtprotoAccount actor="actors/ada.md"/>`, that document holding the two in an `[AtprotoIdentity]` table. Until then the whole project doesn't start | not touched |
| Two routes at one address | Give one another path. Until then the whole project doesn't start | not touched |
| `<Runtime platform="esp32"/>` | `platform="esp32-s3"`, the one board firmware is built for | not touched |

**What looks or runs differently**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| `checked=$record:done` ticked every box | Nothing. A box is ticked where the field is true, and `disabled` and `hidden` follow theirs | not touched |
| `beet list` started your web server beside it | Nothing. A command starts only the command line, so `--server=cli` can go | not touched |
| A release build logged `DEBUG` lines | `RUST_LOG=debug` to have them back | not touched |
| `<ServeScriptSandbox/>` | Take it out. Every router serves the sandbox | not touched |
| `<CreateActor name="System" kind="System">` holding `<CreatePost text=".."/>` | `<Participant role="System">` holding `<PostText text=".."/>`. A person is `<Actor kind="Person"/>` and an agent `<Actor kind="Agent"/>`, named by `{DocMeta{title:".."}}`. Until then the thread has nobody in it | see conversations, above |
| The records routes answered a mistaken call with `500` or `404` | Expect `400`, `409` for a record that exists and `410` for one since removed | not touched |

**In Rust**

| what it was | what to write now | what you saved |
| --- | --- | --- |
| `PostKind` and its variants | A component for each kind, asked for by type: `post.is::<PostText>()` | see conversations, above |
| `TableIndex::new("by_tag", ["post.tag"])`, its path split on each dot | `FieldPath::parse("post.tag")` in place of the string, which is now one name | not touched: an index is not your rows |
| `Row::field("a.b")` | `Row::get_path` for a path, `Row::field` for one name | not touched |
| `RouteVisibility::Draft` | `DocMeta::draft` | not touched |
| `RuntimeConfig::version` as a string | An `Option`, `None` where the package declares no version | not touched |
| `Frontmatter` | `FrontmatterBlock` | not touched |
| `PackageLoader::LOCAL_DID` | `LinkedRepo::LOCAL_DID` | not touched |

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
