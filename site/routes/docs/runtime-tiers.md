+++
title = "Runtime tiers"

[RouteMeta]
visibility = "unlisted"
+++

# Runtime tiers

A runtime tier is a named subset of what a page can ask of its runtime: the calls its scripts make, the records it reads and writes, and the bindings it keeps current. A runtime of a tier serves its subset as a full runtime does, a script that throws the one exception ([Events](#events)), and hands the page to a full runtime for anything else. This page states the two tiers, as contract `2`.

| | full | thin |
|---|---|---|
| calls | every call of the [script bridge](/docs/scripts) | `get_field`, `set_field`, `unset_field` |
| records | every record its user may read or write | patches of the user's own, by a `set` |
| bindings | every binding | a field shown in a text or an attribute |
| structure | builds, moves and removes elements | sets values on the elements the server rendered |

## What a package declares

```jsx
<Package name="garden" version="0.1.0">
	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
	<Runtime name="beet-thin" platform="thin-web"/>
</Package>
```

A package ships a thin runtime by declaring one for the platform `thin-web`, which takes no features and is built from no crate. Its router holds `<ServeRuntimes/>`, which serves the runtime's files. The document a page runs its scripts in needs no declaring, since every router answers it.

Nothing else of a package names a tier. A type's `NeedsRuntime` says how soon it needs a runtime, and whether a thin one serves it, and a type that says nothing needs none. The need of a page is computed as it is rendered.

## What a page needs

| the page holds | what its tab loads |
|---|---|
| nothing live | nothing |
| a key an element claims | a script of the page's own, beside what else it needs |
| values and scripts the thin tier serves | the thin runtime |
| anything else | the full runtime, by the page's `BootPolicy` |

These are a full runtime's wherever they are:

- A record under a `Draft`, a subtree with a session store of its own, and a field the page's query holds.
- A record of the package's, a named record of a collection, and a collection read from the user's home or public repo.
- A counter field.
- A script or a binding of a user's store other than one `IndexedDbStore` holding a `JsonTableStore`.
- A record a type follows without a binding, ie the props a `<ScriptPicture/>` draws.
- A binding deciding a control's state, ie `value`, `checked` or `selected`.
- A default holding bytes or an integer past 2^53 - 1.

## The page's table

A page with anything thin carries one `<script type="application/vnd.beet.page+json">` in its head, the JSON of an `org.beet.ui#pageTable` with each `<` written `\u003c`. `beet schema "org.beet.ui#pageTable"` prints it whole.

| field | holds |
|---|---|
| `contract` | the number of this contract |
| `store` | `database` and `path`, where the tab keeps its user's records |
| `upstream` | the row naming the package those records follow |
| `sandbox` | the address of the document scripts run in |
| `subjects` | each record shown or written |
| `bindings` | each place a field is shown |
| `scripts` | each event answered |

A **subject** has the address its patch is made at, `target`, the patch's `key`, and the `default` its document declares. What a user sets of a component is a subject too, its `default` empty and its `home` the collection of the record setting it in every package. `full` lists the fields something other than a binding follows.

A **binding** has a `node`, the index of its `subject`, a `field`, the text it was `served` with, the text each value is `shown` as in place of its own, and a `slot`: `text`, with the `offset` it starts at in UTF-16 units, or `attribute`, with its `name` and, for a `class`, the element's other `classes`, and `address` where it holds one, ie a link's `href`.

A **script** has a `node`, an `event`, its `source`, a `timeout` in milliseconds, whether it has a `console`, the `record` it reaches with the `scope` its fields are under, and the `user` fields it reaches by component. A reach names its subject and the refusal a `read` or a `write` is answered with, absent where it is allowed. One of a component also lists the `fields` the page shows everything of, and a write to any other hands over.

A **node** is its path from the document, `html`, or `head` or `body` and the index of each child node after it, ie `body/3/0`, comments and texts counted.

## Values

A value is held in the wire form of the [AT Protocol](https://atproto.com/specs/data-model), a float as `{"$type":"org.beet.core#float","value":"1.5"}`.

| value | its text |
|---|---|
| null, or a field that is not there | `null` |
| bool | `true`, `false` |
| integer | its digits |
| float | the shortest digits that read back as it, with no exponent, `1.0` as `1` |
| string | itself |
| list | `[1, two]` |
| map | `{a: 1, b: 2}`, sorted by key |

- An attribute's text is its value's, and a null is the attribute present and empty.
- A `class` is the words of each text the field holds beside the element's other classes, sorted, each once. With none the attribute is removed.
- An `on*` attribute and a `srcdoc` are never written, so the thin tier binds neither.
- An `address` that is a script is removed: its text begins `javascript:` or `vbscript:`, in any case and with control characters and spaces dropped. One left out of the served page was `served` with an empty text.
- A path is keys joined by dots, `[n]` the index of a list. A read of a path that is not there is nothing. A write makes the maps missing on its way.
- A number a script writes is an integer where it has no fraction, and a float otherwise. One past 2^53 - 1, or whose text has an exponent, hands over.

## Layers

A subject's value is its layers, each laid over the last, maps merged by key and anything else replaced:

1. the `default`, as the server rendered it
2. for a component, the user's record in their home
3. the user's patch for this package

A binding shows every layer. A `get_field` of a record reads all of them too, and one of a component reads the patch alone, so a script learns what its user set here.

While an account is signed in its patches are its own, apart from a visitor's of the same browser, and the `localStorage` item `beet:partition:<database>` names it.

A layer that is not there sets nothing. One that did not read, ie a file that does not parse or a patch that is no `set`, is never taken for one that is not there: its bindings stay as they were and a call on it goes to a full runtime.

## Calls

A call is a line of JSON, `{"id":1,"op":"get_field","entity":"..","path":"count"}`, and its reply `{"id":1,"status":"ok","value":3}` or `{"id":1,"status":"err","message":".."}`.

| `op` | takes | answers |
|---|---|---|
| `get_field` | `path`, `component` | the value, nothing where there is none |
| `set_field` | `path`, `value`, `component` | nothing |
| `unset_field` | `path`, `component` | nothing |

- `entity` is what the script was handed as `input.target`, and names no other.
- `component` is there for `target.user("Theme")`, whose fields are the user's own of that component, and absent for the record around the element.
- `target.with_field(path, func)` is a `get_field` then a `set_field`.
- A call the script's `ScriptConfig` refuses is answered with the refusal, which the script may catch.

## Events

- `click` is the one event the thin tier answers. It runs the script of each element clicked, from the inmost outwards.
- A key an element claims, ie `bx:token:activate=$token:PrimaryInput`, clicks it in either tier. The element's `aria-keyshortcuts` names the key and exactly the modifiers held with it, and a key pressed in a control or an editable text is the browser's own. Any other intent is a full runtime's.
- A page's scripts run one at a time, in the order of their events, in either tier.
- Each script runs in a [sandbox](#sandbox) of its own and is stopped at its `timeout`.
- One event is one run. A thin run reads its records once, its scripts see each other's writes, and its writes are stored together as it ends.
- A script that throws or is stopped has its error written to the console. In the thin tier none of its writes is stored, and in the full tier those made before it threw are.

## Writes

A write is stored as an `org.beet.patch` in the user's own store, the same bytes from either tier:

```json
{
  "$type": "org.beet.patch",
  "set": {
    "count": 3
  },
  "target": "routes/counter.bsx#0/org.beet.core#value",
  "written": "2026-12-24T16:24:24.765Z"
}
```

- A record's `set` is what differs from its default, and the patch is removed where nothing does. A component's is every field its user set.
- The first patch of a store is written with the page's `upstream` row.
- Every other row of the store keeps its bytes.
- A write is announced to the origin's other tabs, which show it: the string `written` posted on the `BroadcastChannel` named `beet:records`.

## Store

A tab keeps its user's records in the IndexedDB database `store.database`, at version `1`, in its one object store `blobs`. Each open runs under the exclusive [Web Lock](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API) `beet:indexed-db:<database>`, and an open that only reads aborts the creation of a database that is not there.

The records are one file, a value of bytes under the key `<path>/@root.json`, or `<path>/<partition>.json` for a signed-in account, with no `<path>/` where the table names none. It is JSON of each table by its collection and each row by its key, indented by two spaces, every map sorted by the UTF-8 bytes of its keys, ending in one newline. A patch is a row of `org.beet.patch` and the `upstream` the row `self` of `org.beet.upstream`. A table left with no row is removed, and so is a file left with no table. A write reads the file and replaces it in one transaction.

What a user sets of a component in every package is the row `self` of the component's collection, in the database `beet:home`, which the thin tier only reads.

## First paint

`localStorage` holds a copy of each row a page shows, so a page shows it before anything paints, and the store corrects it after. A copy is the row's JSON under `beet:paint:<database>/<collection>/<key>`, `<database>@<partition>` for a signed-in account, and a row whose JSON is over 4096 bytes has none.

A row no page shows without a world, ie a patch that inserts an element, is marked for the origin's service worker instead, which renders the pages of a browser holding one. A thin runtime writes no such row, so it marks none.

## Sandbox

A script runs in a worker, made by a frame whose `sandbox` attribute is `allow-scripts` alone, showing the document at the table's `sandbox`. That document is served with this policy, its one script named by its hash:

```
default-src 'none'; script-src 'sha256-..' 'unsafe-eval'; worker-src blob:; sandbox allow-scripts
```

So a script has no origin, no storage and no network, and reaches the page by its calls alone. The frame posts `beet:ready`, is handed one request, `source`, `input`, `world` and `console`, and posts a line of JSON an event: `world` with a `call`, `console` with a `stream` and a `line`, `output`, or `error` with a `message`. A frame silent a second after it loads hands over.

## Handing over

A thin runtime boots the page's full runtime, and changes nothing in the page after, where:

- a script makes any other call, names another entity, or passes a value or a path the thin tier has none of
- a call reaches a store or a patch that did not read, or a node is not as the page's table says
- a write is to a field listed in `full`, once it is stored
- an element marked `data-beet-boot` is clicked or toggled
- the page's table is of another contract

The event is answered again from its start by the full runtime, with none of the thin run's writes stored, and each event after it follows in order. A page whose package ships no full runtime for the browser answers the call with an error naming it.

## Conformance

`crates/beet_ui/src/render/thin/conformance/` holds the cases an implementation is held to, each a `name`, what is `given` and what to `expect`, or that it `escalates`.

| file | holds |
|---|---|
| `shown.json` | the text of a value |
| `path.json` | a read of a path |
| `merge.json` | one layer over another |
| `difference.json` | what a patch sets over a default |
| `write.json` | a user's store after a run's writes |
| `portable.json` | whether JavaScript holds a value |
| `script.json` | whether an address is a script |
| `keys.json` | whether a key pressed is one an element claims |
