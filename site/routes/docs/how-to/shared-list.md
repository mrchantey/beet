+++
title = "How to share a list between devices"
description = "A small app that saves, used from a laptop and a phone, with no Rust and nothing to compile."

[RouteMeta]
visibility = "unlisted"
+++

# How to share a list between devices

This guide shows you how to make a list that is kept, opened on a laptop and a phone at once. It needs the `beet` binary, which the [first tutorial](/docs/tutorials/guestbook-scenes) installs, and nothing is compiled. Setting a list up takes a terminal, as no web page does it yet, and everybody you share it with then needs only a browser. The list here is what is broken in a project, each entry a few words and whether it is done.

You will end with this folder:

```text
bugs/
  main.bsx
  templates/Layout.bsx
  routes/index.bsx
  scripts/list.js
```

If the folder is in a git repository, first add these two lines to its `.gitignore`. Beet makes both folders: `.beet` holds what your files compile into, and `.records` what people write. Leave `.records` out if you want the list itself in your history.

```text
.beet/
.records/
```

## Say what is kept, and who may change it

```jsx
<!-- main.bsx -->
<RuntimeConfig title="Broken things" description="What is broken in this project"/>
<Collection name="org.example.bug" owner="package" key="any" read="anyone" create="anyone" set="anyone">
	<StringField name="title" required/>
	<BoolField name="done"/>
</Collection>
<CallOnReady {(CliServer, HttpServer{port:8080})}>
<JsonTableStore path=".records" {PackageTableStore}/>
<Router {(HelpHandler, Layout(Document("templates/Layout.bsx")))}>
	<ServeRecords/>
	<Route path="scripts" {AssetsFolder{src:"scripts"}}/>
	<RoutesFolder src="routes"/>
</Router>
</CallOnReady>
```

- `<Collection>` declares what an entry holds. Its name is one nobody else uses, a domain of yours written backwards and then a word for the entry. `owner="package"` makes it one list for everybody, where a collection that says nothing keeps a list of their own for each user.
- A field is `<StringField>`, `<BoolField>`, a number (`<I64Field>`, `<F64Field>` or a smaller one, ie `<U8Field name="severity" min=1 max=3 default=1/>`) or one of a few words, `<EnumField name="severity" variants=["annoying", "bad"]/>`. Add one whenever you like: an entry made before it reads its `default`. Anything else, once entries are saved, takes [more care](/docs/how-to/change-a-list).
- `read`, `create` and `set` say who may do each. Nobody may remove an entry, since no `delete` is written. `anyone` means what it says, so read [who can reach it](#open-it-from-another-device) before you start it for a network.
- `<JsonTableStore>` keeps the entries in a file, and `{PackageTableStore}` makes it the place for what the package keeps for everybody. Without one a list for everybody is refused, rather than kept only until the server stops.
- `<ServeRecords/>` answers the page's reads and changes.
- The `scripts` route serves the page's script.

## Write the page

The layout gives the page beet's own look:

```jsx
<!-- templates/Layout.bsx -->
<PageShell flow=ShellFlow::Document>
	<main>
		<slot/>
	</main>
</PageShell>
```

The page is a form, an empty list and a [script file](/docs/scripts) for the browser, the one kind of script a page runs itself. A terminal runs no script file, so `<noscript>` holds the same list written with beet's own scripts, which it does run:

```html
<!-- routes/index.bsx -->
<h1>Broken things</h1>
<noscript>
	<p>Tab moves, Space ticks, Enter adds, Page Up and Page Down scroll, Ctrl+C leaves.</p>
	<Form {ClearOnSubmit} bx:event:submit="target.create_record('org.example.bug', {title: input.values.title})">
		<label>What is broken <TextField name="title" {FocusOnAdd}/></label>
		<Button variant=ButtonVariant::Filled>Add</Button>
	</Form>
	<ul {RecordRows{collection:"org.example.bug", reversed:true}}>
		<template><li><input type="checkbox" checked=$record:done/> {$record:title}</li></template>
	</ul>
</noscript>
<form id="add" hidden>
	<label>What is broken <TextField name="title" required autocomplete="off"/></label>
	<Button variant=ButtonVariant::Filled>Add</Button>
</form>
<p id="problem" role="alert"></p>
<div id="list"></div>
<script src="/scripts/list.js" defer></script>
```

The script asks for the entries, draws them and sends each change:

```js
// scripts/list.js
const add = document.getElementById('add');
const list = document.getElementById('list');
const problem = document.getElementById('problem');

async function ask(method, params, options) {
	const query = new URLSearchParams({ collection: 'org.example.bug', ...params });
	const answer = await fetch(`/xrpc/org.beet.records.${method}?${query}`, options);
	const body = await answer.json();
	if (!answer.ok) throw new Error(body.message);
	return body;
}
const change = (params, verb, value) => ask('changeRecord', params, {
	method: 'POST',
	headers: { 'content-type': 'application/json' },
	body: JSON.stringify({ ops: [{ verb, value }] }),
});

function entry({ key, value }) {
	const label = document.createElement('label');
	label.style = 'flex-direction: row; align-items: center; gap: 0.75rem; padding: 0.5rem 0';
	const box = document.createElement('input');
	box.type = 'checkbox';
	box.style = 'width: 1.5rem; height: 1.5rem';
	box.checked = value.done;
	box.onchange = () => show(() => change({ rkey: key }, 'set', { done: box.checked })
		.catch((err) => { box.checked = value.done; throw err; }));
	label.append(box, value.title);
	return label;
}
// an answer holds a hundred entries at most, and a cursor to the next
async function entries(cursor) {
	const page = await ask('listRecords', cursor ? { cursor } : {});
	return page.cursor
		? [...page.records, ...await entries(page.cursor)]
		: page.records;
}
let shown, refused;
async function show(work) {
	try {
		await work?.();
		// the newest first
		const records = (await entries()).reverse();
		// drawn again only once changed, so a box keeps the focus
		if (shown !== JSON.stringify(records)) {
			list.replaceChildren(...records.map(entry));
			shown = JSON.stringify(records);
		}
		// what was not saved is said until something is
		refused = refused && !work;
		if (!refused) problem.textContent = '';
	} catch (err) {
		refused ||= !!work;
		problem.textContent = `Not saved or not up to date: ${err.message}`;
	}
}
add.onsubmit = (event) => {
	event.preventDefault();
	show(async () => {
		await change({}, 'create', { title: add.title.value });
		add.reset();
	});
};

add.hidden = false;
show();
setInterval(show, 3000);
```

Each entry has a key, the `rkey` of a call, which it is given as it is created and which sorts by when that was. A change names the key and only the fields it changes, so two devices changing two entries never undo each other. The last line asks again every three seconds, which is how a change made on one device comes to show on the other.

## Start it

```sh
beet --server=http
```

A warning says that `org.example.bug` is under no account this package declares. It matters only once a package is published, so carry on.

Open `http://127.0.0.1:8080` and add an entry. Where something else uses the port, give another, `beet --server=http --port=8081`. Stop the server, start it again and the entry is still there. It is in `.records/@root.json`, beside a row or two of beet's own, which you can read, copy and, while the server is stopped, edit.

While you change the page, start it with `beet --server=http --watch` instead, or an edit shows only once you start it again. Load the page again to see it, or write `<ClientIoRoute/>` beside `<ServeRecords/>` and a page left open loads itself.

Without `--watch` the server goes on with the files it started with, whatever you change beside it, so nobody using the list meets a half-made edit. It says how many files have changed, and that they wait. What people save in the meantime is not a file of yours and shows at once. The one exception is an edit made in a page of the running server, ie to a page's own text: the server reads every file again to show it, and takes your other changes up with it, naming each in its log.

The same list can be read from a terminal, the server running or not:

```sh
beet xrpc/org.beet.records.listRecords --collection=org.example.bug
```

## Open it from another device

A server answers its own machine alone until you say otherwise. Stop it, and start it for the network you are on:

```sh
beet --server=http --host=0.0.0.0
```

The line saying it is listening ends with the address to open on the phone, ie `http://192.168.1.20:8080`. If the phone waits and gets nothing, a firewall on your machine is the usual reason.

Everybody on that network can now read the list, add to it and change it, without a password, and what they send isn't encrypted. That suits a network at home and not one in a cafe. Your files stay yours: `.records` and `main.bsx` are never served.

There is no shared password to set. To let in only people you know, each needs an atproto account, ie the one they have on Bluesky. Keep the list under an account or a group, write `members` in place of `anyone`, and give the page a way to sign in: [Scenes](/docs/scenes#who-a-list-is-for) explains each, and it is a good deal more to set up than this page. `signed-in` doesn't do it: anybody may make an account, so it lets in whoever does.

## Use it from a terminal

A machine with `ssh` and nothing else can use the list too, through what `<noscript>` holds. In `main.bsx`, write `SshTuiServer` beside the web server, `<CallOnReady {(CliServer, HttpServer{port:8080}, SshTuiServer)}>`, and start both:

```sh
beet --server=http,ssh --host=0.0.0.0
```

Then, from the other machine:

```sh
ssh -p 8339 192.168.1.20
```

An entry added or ticked there shows in the browser and the other way round, and closing the window loses nothing but what is typed and not yet added. Anybody who can reach the port is let in as they are on the web page, with no password and no account asked. What they send is encrypted.

## Where to go from here

- If each user should have a list of their own, [Scenes](/docs/scenes) has the list as beet's own scripts write it. On a web page those run in a browser runtime, which a package builds and ships.
- When a field needs another name, or has to go, [how to change what a list keeps](/docs/how-to/change-a-list) keeps what is already saved.
- If the list needs a sidebar or more pages, [how to make a site from a folder of markdown](/docs/how-to/markdown-site) begins from the same folder.
