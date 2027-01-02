+++
title = "Scenes"

[RouteMeta]
order = 1
visibility = "unlisted"
+++

# Scenes

A scene is beet's unit of everything. It describes structure and behavior as data, every document of a package compiles into one, and a runtime runs from scenes and nothing else, so changing a scene changes the software. This page is about what a scene is, where it comes from and how a runtime loads one. [A guestbook from a scene](/docs/tutorials/guestbook-scenes) builds one.

## Files, documents and scenes

A package is a folder, its root the folder holding its entry document (`main.bsx`), and everything in it is a file. A file a parser reads is a document: BSX, HTML, markdown, the structured formats and plain text all are. Compiling a package turns each document into a scene, and any other file, an image or a font, stays a blob the scenes reference by path.

A scene is pure content. It is keyed by the content id of its body, so two packages, two branches or two versions whose document did not change share one scene, and nothing about where it came from is folded into it.

## The shape

A scene body is a set of entities, each holding components keyed by identifier, plus resources, which are singletons belonging to the scene as a whole. Relations like `ChildOf` are ordinary components referencing another entity, so hierarchy and every other structure ride the same mechanism.

```json
{
	"$type": "org.beet.scene#body",
	"resources": {
		"org.beet.vnd.bevytime#time": 393933892
	},
	"entities": {
		"0": {
			"org.beet.vnd.bevyecs#name": "Bob"
		},
		"1": {
			"org.beet.vnd.bevyecs#childOf": "0"
		}
	}
}
```

Every value is the serialized form of strongly typed data, which keeps a scene both human-editable and machine-checkable. Entity keys stay stable across saves and file order is child order, so a scene diffs and merges the way a document does.

## Representations

The encoding is not the scene. A compiled scene's body is stored as postcard bytes, and a structured document may author the same body directly in JSON, as above. BSX markup and markdown are ways of writing one for a person. The guestbook's `main.bsx` is a document, and compiled it is a scene:

```jsx
<CallOnReady {CliServer}>
<Router>
	<Route path="/" {FixedPage}>
		<h1>Guestbook</h1>
		<p>Nobody has signed yet.</p>
	</Route>
</Router>
</CallOnReady>
```

Each tag is an entity and its head, the type it most is, its attributes that type's fields, each `{spread}` a further component riding on it and each nested tag a child. `<Entity>` is an entity with no head, carrying only spreads. A quoted attribute value is a string and an unquoted one typed, `min=1`, `tags=["a", "b"]`, `props={title:"Hi"}`, never braced, since braces in markup escape into a value and after `=` the value is already there. Written as JSON it compiles to the same scene, and a runtime cannot tell the two apart.

## Branches, package records and releases

A package is an atproto space of its account, its private working home, and three records describe it there. A branch record is the working files, every path naming its blob, rewritten by every edit. A package record is that branch compiled: every document's scene by path, what each document needs loaded with it, and the meta the package's plugins hoisted. A release is a package record frozen under its version and never rewritten, and the newest without a prerelease is also `latest`.

Releasing keeps a version in the space, so it may stay private, numbered by what changed ([Package versions](/docs/versions)). Publishing copies a release byte for byte, with every scene and blob it names, to the account's public repo, where anyone can read it. Every reference is a content id, so a release's own id commits to the whole version, and a runtime can check that what it fetched is what was released.

## Loading

A runtime is handed a package, a scoped repo and a name, and nothing else. It reads the package record of a branch from the space when developing, or a release from the public repo when published, the same code for both, and hashes every record and blob it fetches against the content id that named it before it uses anything, refusing a mismatch outright.

Each document has a load set, the scenes and blobs it reaches through its instances, so loading the entry is one round trip, through a local cache that never invalidates since a content id names its content. A set's requirements, the features a runtime must have, are checked before any of it is fetched. An instance marked lazy, a route's page among them, is outside its parent's set and fetches its own as it activates.

Every `<Instance>` binds to its scene by path, and each instance is a clone of the scene held once, its entities, state and input its own, built under the instance so its bindings read outward from there. A branch a binary cannot run, behind a `bx:cfg` it does not meet, is left as a tombstone as the scene links, so one scene serves every target.

`beet --entry=..` compiles the package into its `.beet/pds/` first and loads its package record, so a source directory and a hosted package load the same way, and a runtime with no compiler loads one someone else compiled, `--package=at://<did>/<name>`.

## Fields and props

A document declares its schema as fields, each an entity of its own that renders nothing, its tag its kind, and the compiler folds them into the document's schema, the same schema every other value in beet validates against. Every field holds a value, the default its author wrote or else its kind's zero, so an instance passes one value, its props, holding only what it changes, which the schema completes and checks at compile and again as the instance builds. A typo, a wrong kind or a `required` field left out is refused where it was written.

```html
<!-- widgets/Card.bsx -->
<StringField name="title" required description="The card's heading"/>
<U32Field name="count" min=1 max=12 default=3/>
<section><h2>{$prop:title}</h2><slot/></section>

<!-- a page -->
<Instance document="widgets/Card.bsx" props={title:"Intro"}/>
```

The same schema is what a route asks of a request. An instance spreading `{RequestProps}` opts its document's fields in as the inputs of the route rendering it, `<Instance document="design/Logo.bsx" {RequestProps{pin:["mode"]}}/>`, so `--help`, a strict url space, an agent's tool and a generated `<RouteForm route="..">` all read the one declaration, and a request's params resolve over the inline props in the order they were written, the defaults filling the rest. Editing props and invoking a route stay apart: a form over a route edits a draft of its own, and only its submission runs the route, as a link would, while an edit of an instance's props redraws the instance and runs nothing. The router's README, Params, holds the full spelling.

A document of fields alone is a shape, which another document's field or a seed names by path, so the shared part of a larger schema is a file. Since a field is an entity, editing a document's schema in the scene editor is a scene edit like any other, and every instance follows, one the new schema refuses showing why in its place. The full grammar is the BSX authoring rules, the scene crate's `bsx` module docs.

## Records

What a running scene writes is a record, never its document. A binding `{$record:count=0}` reads and writes the nearest record, and with none in reach it is an inline record on the root of the document it is written in, `=0` its default. An inline record made so belongs to that document alone, so content passed into an instance's slot never writes the instance's, and a `{Record}` written on an element is what every document beneath it shares. An inline record is named by its place, the document a launch or a route activated and the chain of instances down to it, `routes/index.md#0/Instance.0>0/org.beet.core#value`, so two instances of one counter hold two counts and a paragraph added above them renames neither. A `bx:ref` names an entity wherever it moves, so wrapping or moving it keeps its record, and a record whose place a restructure removed is reported and kept, applying again if the place returns.

```html
<!-- main.bsx: the user's records kept in the browser's storage -->
<LocalStorageStore store_name="user" {(JsonTableStore, UserTableStore)}/>
<Router>..</Router>
```

A package designating a `UserTableStore` keeps what its user sets over each default there, read back on the next build of the scene, so a count survives a reload, a restart and the user's next visit, while an author's changed default still reaches every field nobody set. Nothing is written by a read. The designation sits on the store's own declaration and is found per package, so it never stands above the tree it serves. A package designating none keeps its users' records in memory. `<PackageSpaceStore {UserTableStore}/>` keeps its users' records as atproto keeps a record, in a repo in the package's space: the account's it names, else the one the package was read from, a source directory's `.beet/pds/` for the account running it and a browser's own copy of that in front of it.

A record anyone reads by name is a record of a collection the entry declares, addressed by the collection and a key, so any scene reaches it by naming the same two. Its fields are the record's schema, and `{Record{id:"org.beet.beetmania.settings"}}` binds its `self` record, completed from those fields' defaults, while `bx:for="$collection:<name>"` lists the collection, each row its own record. A collection's verbs are an event script's, `target.create_record(collection, value)` creating a record over the fields' defaults, its key minted on the device, and `target.delete_record()` deleting the record the element is bound to, a row's for a button inside it, each listing the collection again. A collection's seed is a file of its first records: read through until a layer holds a record of it, copied into the layer whole with the first write, and never read there again, so an author's changed seed reaches a user who never wrote and none who did, and a user who removed every record keeps none. A seed is a file of the package like any other, so it is read by anyone who reads the package's files and a release carries it: for a package collection only some may read, the compile warns that its seed's records are public, so seed nothing and give the collection its first records once it runs, as the package's operator. A collection takes its fields from a document of the package with `fields`, `<Collection name="org.beet.beetmania.logo" key="tid" fields="design/Logo.bsx"/>`, so a shape a page edits is written once. A document's fields are offered to other packages with a `<SchemaDef>`, which publishes them under an id a `<SchemaField>` anywhere names, as the [how-to](/docs/how-to/share-a-shape) shows. A collection named for a registered component type's own, declaring no fields, takes that type's, so `<Collection name="org.beet.ui.theme"/>` keeps a user's named palettes, each a value of the theme.

```html
<!-- main.bsx: each user's todos, seeded with one -->
<Collection name="org.beet.beetmania.todo" key="tid" seed="seeds/todos.json">
	<StringField name="title"/>
	<BoolField name="done"/>
</Collection>
<ul bx:for="$collection:org.beet.beetmania.todo">
	<li>
		{$record:title}
		<button bx:event:click="target.with_field('done', done => !done)">Done</button>
		<button bx:event:click="target.delete_record()">Remove</button>
	</li>
</ul>
<button bx:event:click="target.create_record('org.beet.beetmania.todo', {title: 'Plant beets'})">Add</button>
```

On a web page these buttons are answered by a browser runtime the package ships, and do nothing in a package that ships none. [How to share a list between devices](/docs/how-to/shared-list) writes a list with none, its page asking the server itself.

A list of records spreads `{RecordRows}` over an element holding a `<template>`, a row cloned from it per record, each holding its own: a collection's records by key, `collection`, beside the package's files under `folder` by stem, each read as a value of the document `fields` names, a file of other fields left out, so one list shows the package's designs beside the user's own. `bx:for="$collection:<name>"` and `bx:for="$folder:<path>"` are its shorthand. A user's edit of a file is a patch over it in their layer, never a write to it. Each row is marked where it lives, its element carrying `record-upstream`, a file or a seeded record the user has changed nothing of, `record-changed`, one they have, or `record-created`, a record the user created, a terminal leading them with the word, and `<RowLabel/>` and `<RowMarkLabel/>` show a row's name and its mark as text. `target.open_record()` opens a row: each element spreading `{RecordRef($entity:<list>)}` binds the open row's record, the row carrying `record-open`, so an editor beside the list edits whichever row is open, and beneath a draft each row keeps its edit, marked unsaved, until it is saved or discarded.

A row answers the rest of the verbs. `create_record(collection, value, key)` creates under `key`, `save_record_as(key)` creates a record of the list's collection from the open row's value, dropping the source's edit once the create lands, `rename_record(key)` moves a record to its key in one write of its layer, `delete_record()` removes it, the page offering its undo in a toast, which puts it back as it was stored whatever its fields have become since, and `revert_record()` puts a file or a seeded record back as upstream holds it, while `commit_record()` writes a file's edit into the file itself, and `commit_record(name)` writes any row's value as a new file of the list's folder, refused unless the package's author runs it from its source, so a visitor's save stays a patch of theirs and nothing is released, published or committed to git. A page its source launch serves commits through that launch, which writes the file for a caller on its own machine alone, so the author commits from the browser tab on their local serve. There every row also carries `record-committable`, so a page offers the commit where it lands alone, a `<Rule within="record-committable" class="..">` reaching the button inside it. A verb naming no key, `save_record_as()`, `rename_record()`, `commit_record()` or a create, takes the name typed in the list's `<RecordName/>`, a text field bound to the list as an editor is, emptied once the verb lands, so a page asks for a name with no browser `prompt`: a create mints a key where the field is empty, a rename is refused and a commit writes the open file. A create, save as, rename and delete each write the record's layer beneath any draft, and none overwrites a record held: a key held is refused, as is one that is no legal record key, naming the nearest legal spelling. A rename and a delete act on a record of a collection alone, so a file offers neither. `select` names the url param holding the open row's name, so the open row and its unsaved edit survive a reload, the session ending with its tab: the edit rides in the url's other params as a selected `RecordParams`'s does, laid into the draft again as the page is built for that url. `open` names the row the list opens where the url names none, ie `open:"default"`, the design a plain url shows. A list whose layer fails to answer is marked with its failure, its rows kept as last listed, and every list is listed again as a verb or another tab writes.

```html
<!-- main.bsx: <Collection name="org.beet.beetmania.logo" key="any" fields="design/Logo.bsx"/> -->
<section {Draft}>
	<ul bx:ref="logos" {RecordRows{folder:"design/logos", collection:"org.beet.beetmania.logo", fields:"design/Logo.bsx", select:"logo"}}>
		<template>
			<li><RowLabel/> <RowMarkLabel/> <button bx:event:click="target.open_record()">Open</button></li>
		</template>
	</ul>
	<div {RecordRef($entity:logos)}>
		<p>{$record:hue}</p>
		<label>Name <RecordName/></label>
		<button bx:event:click="target.save_record_as()">Save as new</button>
		<button bx:event:click="target.rename_record('teal')">Rename to teal</button>
		<button bx:event:click="target.delete_record()">Delete</button>
		<button bx:event:click="target.revert_record()">Revert</button>
	</div>
	<button bx:event:click="target.save_draft()">Save</button>
</section>
```

Each verb is also a component a control spreads, `{RecordAction::SaveAs}`, which asks for it on a click with no script, as `{RecordAction::Open}` in a row opens it. Two act on a component rather than a row's editor: in a list of a component type's collection, `{RecordAction::Apply}` sets the row as the user's fields of the nearest such component at once, as the inspector's edit does, and `{RecordAction::Capture}` keeps that component as it stands as a new record, under the name typed in the list's `<RecordName/>`.

A `<Designer>` is that whole page generated from one document: `<Designer document="design/Logo.bsx" presets="design/logo" collection="org.beet.site.logo"/>` lists the files of `presets` beside the user's records of `collection`, opens one in a draft into a form generated from the document's fields, and draws it with the document's own body, an instance whose props are the open record. Its default slot's children are drawn by the same props beside it, and its `actions` and `panel` slots hold the page's own controls. The [how-to](/docs/how-to/document-tool) builds one.

A record that does not exist reads its default, and a record its layer cannot answer is never read as one that does not exist. A layer that did not answer, refused, or answered bytes that are no value fails the record, as does a named record whose collection's fields refuse what is stored, `invalid`, or whose fields cannot be resolved. A failed record keeps its default on screen and is marked: its elements carry the classes `record-failed` and `record-<kind>`, ie `record-invalid`, for a page to style in its own words, and a terminal leads them with `[invalid]`. Nothing is written to it while it is failed, an edit made meanwhile staying on the page, and the next build of the scene reads it again. Its bytes are never rewritten until its owner acts: `target.reset_record()` removes what is stored, so the record reads its default again with any edit laid over it, and `await target.export_record()` answers `{ row, failure }`, the row as written and why it failed, to keep or repair by hand.

A package designating no `UserTableStore` leaves where its user's saves go to the runtime showing it, and somebody connected over ssh is never given one it designates, the runtime's own. A terminal whose process serves nobody else keeps them on its user's device, under their data directory and apart for each package, so they are there the next time that user opens it, signed in or not. One served to others, over ssh or beside `--server=http`, keeps nothing on the machine serving it, only in the session its surface keeps, so what a person saves, their theme with it, is theirs alone and goes as they leave, unless they sign in where the server lets them. A collection `kept="runtime"` goes to their part of the tables the server designates `RuntimeTableStore`, the server being the package's runtime, and where it designates none goes even so as they leave, and they are told as they sign in. Each says so the first time something is saved: `Saved on this device`, `Saved until this session ends`, or `Saved until you disconnect, sign in to keep it`. A page many people see at once is nobody's, so it saves nothing of anyone's and says why. A connected person's changes to a component of the document other than its `Theme` are refused, since everybody there sees the one document. `<RecordChanges/>` copies a record's changes to the clipboard of whoever the surface is shown to, a terminal's client over ssh too, and pasting them loads it again, so the user keeps a record past the session as text.

A component holds one value, whoever set it. What the user alone set of the nearest one reads as `$user:Theme.scheme`, nothing where they set none, so a control shows their choice rather than its effect. A script writes it through `target.user('Theme')`, whose `unset_field` puts back what stood there before they chose:

```html
<main {Theme{scheme:"dark"}}>
	<p>You chose {$user:Theme.scheme}</p>
	<button bx:event:click="target.user('Theme').set_field('scheme', 'Light')">Light</button>
	<button bx:event:click="target.user('Theme').unset_field('scheme')">As the page has it</button>
</main>
```

A subtree spreading `{Draft}` edits a draft: every record a write beneath it reaches is written to the session, read beneath it over what is stored, so the subtree sees its edits while every element beside it shows the saved value, and each element bound to a drafted record carries the class `record-unsaved`, a terminal leading it with `[unsaved]`. `target.save_draft()` writes the draft into each record's own layer, one write per layer, and `target.discard_draft()` drops it with nothing written, each emptying the draft so every element beneath it reads what is stored again. A reset in a draft is an edit like any other, setting the working value to its fields' defaults until it is saved, while a reset outside one removes the record, so it reads its defaults and nothing stores them. A draft's tables are its own, so it sits on an element declaring none.

```html
<section {Draft}>
	<p>{$record:count=0} beets planted</p>
	<button bx:event:click="target.with_field('count', count => count + 1)">Plant</button>
	<button bx:event:click="target.save_draft()">Save</button>
	<button bx:event:click="target.discard_draft()">Discard</button>
</section>
```

A record spreading `{RecordParams}` is bound to the query of the page showing it, so a link carries what its user changed. The url is laid over the record as the page is built, each field a param spelled as its path, `?hue=green&stem.height=0.8`, so the server's first paint shows it, and each edit replaces the params the `RecordParams` owns in place, nothing navigated, saved or added to the tab's history, every other param kept where it stands. Without a selection the url lays over the fields' defaults alone, reading and writing nothing stored, so a link shows its sender's changes and never the recipient's own. `{RecordParams{select:"design"}}` names the param selecting a record of the bound collection, `?design=3lf2a7kq3xc2a&hue=green`: the url is then the changes from that record, laid over it in the nearest draft's session or one of its own, so a draft's save writes them into the record and nothing else does. `only`, `except`, `pin` and `key` narrow the params as `RequestProps` does and a sensitive field is never one. A route showing the page declares the params a `RecordParams` owns, so `--help` and a strict url space read them, and the compile refuses anything else reading one, an instance whose props bind the record taking no `RequestProps` at all, so the url is read once. Its params are declared from the record's shape, its authored value or its collection's fields, so a record shaped only by its bindings, `{$record:count=0}` with no `{Record}` written, refuses the compile. A param that does not read, or a selection naming no record, marks the record's elements `record-params-failed` with its kind, `record-params-malformed` or `record-params-missing`, the url kept as written. An edit whose url would pass 2048 characters, or a history write the tab refuses, leaves the last url written and marks them `record-params-stale` until the state fits again. `await target.share_url()`, from any element beneath it or bound to it, answers a link carrying the changes from what every recipient holds, the fields' defaults or the file a list has `open`, with the selection left out, so it means the same to anyone. A list naming no row to `open` refuses, since such a link would show nothing.

```html
<section {Record{id:"org.beet.beetmania.logo"}} {RecordParams{select:"design"}}>
	<p>{$record:hue}</p>
	<!-- the url's changes as text, one param per line, edited in place -->
	<RecordChanges/>
</section>
```

The user's space for a package is everything they wrote there on this device, their records and their patches over its scenes, and two verbs act on it whole, from any element under the package. `target.reset_space()` discards it, so the package reads as a visit that never wrote. `target.sync_space()` syncs it with the tables the package designates `SyncTableStore`, ie a server's through `<HttpStore base="/sync" {(JsonTableStore, SyncTableStore)}/>`, record by record against what both last synced: a record one side changed takes that side's, and one both changed merges field by field, a counter moved by both and a field both set as the later write has it for a patch, as this device has it for a record. Each verb reads every record shown again, and a script awaiting one sees its refusal, ie a space that syncs with nothing, to show where it asked: a refusal never ends the user's runtime. `<PackageSpaceStore {(SyncTableStore, AccountRef($entity:me))}/>` designates the signed-in account's repo in the package's space, created as it lands, so `sync_space()` uploads what the user wrote on this device to their account, and another device signed in to it syncs the same records.

A collection the package's server must answer over while its users' devices are off declares `kept="runtime"`. The user's records of it are then kept by the package's runtime, a store of its own for each account that no other account or package reads, in the tables it designates `RuntimeTableStore`, and no longer in their space. Nothing else about a page changes: it reads and writes the copy on this device at once, with or without a network, and while the user is signed in that copy and the runtime's are brought together as either changes.

```html
<DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
<ServeRecords/>
<Collection name="org.beet.beetmania.message" kept="runtime" key="tid">
	<StringField name="text"/>
</Collection>
```

Those records are the user's to move. Anyone may serve the same package, and `<UserRecordsControl/>` shows a user who keeps theirs and takes the address of another to keep them from then on, on every device of theirs. Their devices copy the records to the user's own account within an hour of a change, so where a runtime vanishes the user may move them without it: they are told when the copy was made, the next begins from it, each device sends what it was told since, and what only the lost one had changed is offered to the user should it return. Keeping them elsewhere takes one more sign in, since a page may reach only the servers its user agreed to. An account whose server keeps no private space can do neither: its records stay with the package's own runtime, which the control says. The author bounds what each account may keep there, `{RuntimeTableStore{account_bytes:50000000}}`, and a user who meets the bound is told what waits on their device.

A collection of the package's own is one shared list, `owner="package"`, and a page shows what somebody else changes in it as they change it, once the package's tables are a `<DurableObjectStore/>` and its router declares `<ClientIoRoute/>`:

```html
<DurableObjectStore binding="TABLES" {PackageTableStore}/>
<ServeRecords/>
<ClientIoRoute/>
<Collection name="org.beet.beetmania.task" owner="package" key="tid"
	read="signed-in" create="signed-in" set="signed-in" delete="signed-in">
	<StringField name="title"/>
</Collection>
```

The server says only that the collection changed and each page reads it again as its own user. Somebody who may not read it is shown nothing and isn't told that it changed either, so somebody let in while they have the page open loads it again to see it. What a user is typing stays as they typed it.

Such a package can also work for a user while every device of theirs is off, ie answer a message as it arrives, once it says why and they agree:

```html
<Background reason="Answers your guests while your phone is off"/>
<ServeBackground/>
```

`<UserRecordsControl/>` shows the user that reason with a button to let it, which asks them at their own server, and one to stop it. Until they agree nothing runs for them, and after they stop it, at once there or within the hour at their own server, nothing does again and whatever the runtime held to act as them is dropped. The same control erases every record the runtime keeps of theirs, on each device and in the copy at their account, which itself stays as it is.

Whoever serves such a package may choose whom to do it for. Terms spread beside the store, before it keeps anything, keep records for those users alone that ask, each on a plan saying how much is done in a month:

```html
<DurableObjectStore binding="TABLES" {(
	PackageTableStore,
	RuntimeTableStore,
	HostTerms{
		says: "Free while this is tried out.",
		most: 100,
		backup_days: 30,
		plans: [{label: "trial", records_bytes: 50000000, calls: 50000}]
	},
)}/>
<Route path="accounts" {ListAccounts}/>
<Route path="accounts/suspend" {SuspendAccount}/>
<Route path="accounts/resume" {ResumeAccount}/>
<Route path="accounts/plan" {PlanAccount}/>
<Route path="accounts/export" {ExportAccount}/>
<Route path="accounts/end" {EndAccount}/>
```

`<UserRecordsControl/>` then shows a user those terms and a button to agree, and until they do what they write stays on their device. Afterwards it shows how much was done for them this month and the most that is. A user who has had all their plan allows, or whose account was suspended, is told so and until when, and can still read, move and erase what is kept. A message that arrives for them meanwhile is dropped. The routes check nobody, being for whoever runs the server, so they belong with its commands and never beneath its `HttpServer`, among its pages.

A page signs its user in to their own atproto account, with no server of the site's between them and it. The site declares `<AtprotoSignInRoutes/>` in its router, whose files a host of plain files serves, and a page places `<UserAccountControl/>`, a form taking a handle until they sign in and their name with a sign out from then on. A page with words of its own binds `$entity:UserAccount/UserAccount.did` and calls `target.sign_in(account)` and `target.sign_out()`. Someone with no account is offered one where the control names a provider, `<UserAccountControl provider="pds.example"/>`: they read who would keep it, what that provider asks of them and that they may move, as it says so at that moment, then leave for its page and return signed in, `target.create_account(provider)` being the same from a page's own words. Their account may be at any atproto provider, found from the handle alone, and one that lacks what a sign in needs is named to them with what it lacks. The user approves the site on their own server's page, for what the package declares and nothing else, and comes back to the page they left, signed in on every tab of the site for two weeks at most. While they are, a user whose did names a key besides their provider's is told when it was changed and until when they can undo it. A `<Collection from="public">` then reads and writes their public repo and a `<PackageSpaceStore/>` the package's space in their account. What they keep on the device is theirs alone: each account has records of its own there, and what a visitor made goes with them as they sign in.

A terminal of the same package signs in whoever is at it, by the same control. It opens the approval in the browser beside it and shows the address too, and every terminal of theirs on that machine is signed in from then on. It does so only while the process serves nobody else: under `--server=http,tui` the pages are other people's as well, so whoever is at the terminal is signed out of it. What the device kept while nobody was signed in stays the device's, and is offered to the account rather than moved to it.

Someone connected over ssh signs in as themselves where the server says so, `<Route path="serve" {(HttpServer, SshTuiServer, SshSignIn)}>`, and the package asks for their space, `<AtprotoSignInRoutes space=true/>`. The same control shows them a link, which a click copies to their own clipboard, they approve in their own browser, and the page they land on shows one line to paste back into the session, so a link someone sends them signs nobody else in. What they save is then kept in the package's space in their own account, there the next time they connect or open the site signed in, and what they saved before signing in goes with them. The server is granted that space and never their home. The server remembers the sign in for the ssh key they connected with, for two weeks at most and sealed on its disk, unless they clear the box asking for it. The key is all it knows them by, never the user name, and a client with none still gets in, its sign in lasting the connection.

What a user keeps in their account is private by permission and not encrypted, so whoever runs the server that hosts it can read it, which `<UserAccountControl/>` says beside its form. What they keep on the device alone never reaches that server.

The user's home follows them between devices where the site declares `<AtprotoSignInRoutes home=true/>`: a theme set everywhere on one is worn on the next as they sign in there, in packages never opened before, and a permission allowed on one is asked for on no other. Their home on the device stays the one every page reads, so it works offline and signed out, and it is synced with the one in their account as they sign in, after each change and as a page is shown again. Two devices' changes to one record both land, and a permission revoked on either is revoked on both. A second account in the same browser has a home of its own, seeing nothing of the first's, and what the browser held for nobody is offered to an account as it first signs in there and never taken unasked. Asking for the home lets the site's pages read and change all of it, the permissions allowed to other packages among it, so a site asks only where its users trust it as they trust their device. Without it the home stays on the device, and a page still reads only what it was allowed.

### Who a list is for

A collection of the package's own says who may do what to it, each verb a list of who. What nobody is named for, nobody may do.

| who | lets in |
| --- | --- |
| `anyone` | whoever opens the page |
| `signed-in` | whoever has an account, which anybody may make |
| `members` | the people let in, by the list below or a group |
| `author` | whoever made that record |
| `role:admin` | the account the package belongs to, and whoever a group gives that role |
| `nobody` | nobody |

A list for a few people names the account it belongs to, keeps who is in it, and is served as that account:

```html
<AtprotoAccount bx:ref="office" {AtprotoIdentity{handle:"office.example.com", did:"did:plc:.."}}/>
<Collection name="com.example.office.task" owner="package" key="tid"
	read="members" create="members" set="members" delete="role:admin">
	<StringField name="title"/>
</Collection>
<Collection name="org.beet.core.packageMember" owner="package"
	read="members" create="role:admin" delete="role:admin"/>
<CallOnReady {(HttpServer, AccountRef($entity:office))}>
	..
</CallOnReady>
```

Whoever signs in to the page as `office.example.com` lets people in there by their handle and takes them out, with `<GroupMembers manage=true/>` on it. Starting all this takes a terminal and somebody at ease in one. Once it runs, a browser is enough for everybody, whoever lets people in included.

Somebody, or an assistant, who may read a list and never change it has an account of their own and is let in to a list whose writes aren't granted to them: `read="members" create="role:admin" set="role:admin" delete="role:admin"` lets every member read and the account alone write, and a group's [roles](/docs/glossary) tell its members apart. Never give an assistant a password of yours, an app password included, since it may write whatever that reaches.

A page puts its user's part in a group in reach with three controls, drawn alike on the page and in the terminal. `<GroupMembership/>` shows how they stand in it and joins or leaves, asking the group where it lets in only who it approves. `<GroupMembers/>` lists who is in it, for a user who is in it too. With `manage=true` it is also where whoever's role in the group allows it invites someone by their handle, answers who asks to join and takes someone out, so a list its collection grants to `members` says beside it who sees it. `<GroupInvitations/>` lists every group's invitation waiting for them, and placing it is what makes them an inbox to be invited in. The group is the account the page's package belongs to, or the did a control's `group` names, and a site asks its users for their part in groups with `<AtprotoSignInRoutes groups=true/>`.

Changing who is in a group is done as the group. Pressing "Invite or take out" has the group's host ask first whether the page may, which a site declares with `<AtprotoSignInRoutes members=true/>`. The user stays signed in as themselves, and the page can then change the group's members and nothing else of its, no further than their own role lets them, until they say they are done or sign out. Someone who never looked for an invitation has nowhere to receive one, so is let in at once where the group's host allows it. Someone taken out stops reading and changing what the group shares within five minutes, and keeps what they copied before.

A list for a few people needs no group. A package declaring the collection below keeps who is in it among its own records: the account the package is of lets people in, or whoever `create` names, and everyone listed is one of its `members`. `<GroupMembers manage=true/>` shows and changes that list the same way, with nobody to ask first, and somebody taken out is out at once.

```html
<Collection name="org.beet.core.packageMember" owner="package"
	read="members" create="role:admin" delete="role:admin"/>
```

Five such packages are ready made in `examples/starters`: a shared list, a sign up sheet, a notice board, a roster and a poll. Its page has somebody signed in start one of their own with a button, served from then on at a port of its own on the same machine, and they let people in from there.

What a group's members write is moderated from the same pages. `<ReportControl/>` inside a record reports it to the group's moderators, for one of the reasons they take and the rule it breaks, who alone learn who reported it. `<ModerationQueue/>` shows what waits to a user signed in as the group, each member of it by the roles they hold there, and takes it down, puts it back or puts its author out, and a site holding one asks for that with `<AtprotoSignInRoutes moderation=true/>`. Something taken down is gone from every list but its author's and the moderators' own, where `<ModerationLabels/>` says so and lets its author ask for another look, and `<ModerationNotices/>` shows someone what was done about them and theirs, after they were put out too.

A record in a group's space is labeled by the group's own record beside it. A row the package keeps in its tables is labeled by another collection of the package's, which says whose rows it labels and which roles may:

```html
<Collection name="org.beet.beetmania.message" owner="package" key="tid" read="anyone" create="members" delete="author">
	<StringField name="text"/>
</Collection>
<Collection name="org.beet.beetmania.messageLabel" owner="package"
	labels="org.beet.beetmania.message"
	create="role:admin, role:moderator" delete="role:admin, role:moderator"/>
<ul bx:for="$collection:org.beet.beetmania.message">
	<li>{$record:text} <ModerationLabels/> <ReportControl/></li>
</ul>
```

A user signed in as the group is its `admin` there, so the queue takes a row down where that role may label it.

A package that goes to another account, a person's to a group ie, is opened where it is now from the address it had, once its author says so with `beet redirect`. What a user saved for it and allowed it stays where it was until they agree to take it along, asked in a box over the page, and a release named exactly is opened where it was.

A named record is checked against its collection's fields as it is read, after laying it over their defaults: a field added since it was written reads its default with nothing written, and a key the fields no longer declare is hidden from the page, still answered by `listRecords` to whoever may read the collection and kept through every write, so a newer release's field written on another device survives an older one. A create omitting a `required` field is refused naming it. A published collection's fields change only by a release, which is refused where the change would strand a stored record, by atproto's rule: a field's kind changed, a bound tightened, a field added or made required, or a required one removed. The fix is atproto's, a new field under a new name beside the old, or a new collection. A package served from its own folder has no release to refuse it, so its server says instead, as it starts, how many entries a change left behind: [how to change what a list keeps](/docs/how-to/change-a-list). An inline record has no schema to evolve against and is never invalid.

## Layers

What a scene shows is its package's scene with every layer above it laid over it, each a set of patches, later ones winning: the release, the package's records, the user's home, the user's space for the package and the session. The user's home lays a record over every component of its type in every package, so a `org.beet.ui.theme` record of the user's darkens a package that never named a theme, while the user's space holds the user's patches to one package, created by the user's first write there and never by a visit. A layer is laid over a scene where it stands, so a patch arriving or discarded changes only what it sets and the state beside it stays. A patch entering an instance, `main.bsx#0/Instance.0>0/org.beet.ui#theme`, lays over the document that instance shows for that instance alone. A patch is never dropped: one whose target is gone is listed as orphaned and one a later layer removed as shadowed, each applying again when what it names returns. An author's patch whose document's source changed since it was made is reported by `beet check` as moved, kept until discarded. A moved patch reaching its entity through a key the markup counted, `main.bsx#router/Route.1`, is warned of besides, since a `<Route>` written above renumbers the old `Route.1` to `Route.2` and the patch lands on its neighbor: a `bx:ref` name survives that, so name the entity, else discard the patch and make it again.

## Scenes all the way down

The entry document compiles to a scene, and so does a route, a page, a behavior tree, a thread of agents, a deploy stack and a [script](/docs/scripts). A reusable document is instantiated by cloning its scene, so a layout or a widget is a scene the same way a page is.

Because behavior lives in scenes rather than compiled control flow, a scene stays open while it runs. Editing a document, in a text editor, in the scene editor on any surface or through an agent, compiles it into a new scene, and the running software follows. The scene editor keeps its edits as a timeline, so undo and redo, by its buttons or ctrl+z and ctrl+shift+z or ctrl+y, step back or forward one edit, and what the document stores is always the edit shown. The words a scene may use come from the runtime, and when the vocabulary runs out the next layers are [scripts](/docs/scripts) and [plugins](/docs/plugins).

## A draft standard

> 🚧 This section is an early draft, please come and share your thoughts in the [Beet Roomy space](https://roomy.space/did:plc:ldv7dtcgryzerqtffzmleeqm).

Today the format is Bevy scenes. Identifiers are reverse domain def ids computed from each type's rust path, `bevy_ecs::name::Name` as `org.beet.vnd.bevyecs#name`, so a crate or a package names its own types under an authority it holds, extensible beyond the cargo ecosystem. The type registry defines what each component deserializes to, and interoperability reaches as far as the Bevy ecosystem. The work ahead is decoupling the format from any one engine or language, just as [standard.site](https://standard.site) unlocked interoperable blogging platforms.

- **Component definitions.** Components gain published definitions in the spirit of an [ATProto lexicon](https://atproto.com/specs/lexicon), where an implementation supports the definitions it cares about and carries the rest untouched, respecting round-trip retention much as the USD spec does.
- **Script interop.** Scenes embed sandboxed scripts, and the spec will formalize how data and methods pass in and out of the sandbox so a script written against one implementation runs on another.

Beet relates to the scene format the way Bluesky relates to ATProto, one view of an open standard that others can implement, fork or replace, and that independence matters more to us than any feature of the engine. If you are building an engine, a client or an adaptor and want to compare notes, come say hi in the [Beet Roomy space](https://roomy.space/did:plc:ldv7dtcgryzerqtffzmleeqm).
