+++
title = "How to share a list between devices"
description = "A small app that saves, used from a laptop and a phone, with no Rust and nothing to compile."

[RouteMeta]
visibility = "unlisted"
+++

# How to share a list between devices

This guide shows you how to make a list that is kept, opened on a laptop and a phone at once. It needs the `beet` binary, which the [first tutorial](/docs/tutorials/guestbook-scenes) installs, and nothing is compiled. The list here is what is broken in a project, each entry a few words and whether it is done.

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

- `<Collection>` declares what an entry holds. `owner="package"` makes it one list for everybody, where a collection that says nothing keeps a list of their own for each user.
- `read`, `create` and `set` say who may do each. Nobody may remove an entry, since no `delete` is written. `anyone` means what it says, so read [who can reach it](#open-it-from-another-device) before you start it for a network.
- `<JsonTableStore>` keeps the entries in a file, and `{PackageTableStore}` makes it the place for what the package keeps for everybody.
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

The page is a form, an empty list and a [script file](/docs/scripts) for the browser, the one kind of script a page runs itself:

```html
<!-- routes/index.bsx -->
<h1>Broken things</h1>
<form id="add">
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
const change = (rkey, verb, value) => ask('changeRecord', { rkey }, {
	method: 'POST',
	headers: { 'content-type': 'application/json' },
	body: JSON.stringify({ ops: [{ verb, value }] }),
});

function entry({ key, value }) {
	const label = document.createElement('label');
	label.style = 'flex-direction: row; align-items: center; gap: 0.75rem; padding: 0.5rem 0';
	const box = document.createElement('input');
	box.type = 'checkbox';
	box.checked = value.done;
	box.onchange = () => show(() => change(key, 'set', { done: box.checked })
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
let shown;
async function show(work) {
	try {
		await work?.();
		const records = await entries();
		// drawn again only once changed, so a box keeps the focus
		if (shown !== JSON.stringify(records)) {
			list.replaceChildren(...records.map(entry));
			shown = JSON.stringify(records);
		}
		problem.textContent = '';
	} catch (err) {
		problem.textContent = `Not saved or not up to date: ${err.message}`;
	}
}
add.onsubmit = (event) => {
	event.preventDefault();
	show(async () => {
		await change(Date.now().toString(36), 'create', { title: add.title.value });
		add.reset();
	});
};

show();
setInterval(show, 3000);
```

Each entry has a key, here the time it was made, and a change names the key and only the fields it changes, so two devices changing two entries never undo each other. The last line asks again every three seconds, which is how a change made on one device comes to show on the other.

## Start it

```sh
beet --server=http
```

A warning says that `org.example.bug` is under no account this package declares. It matters only once a package is published, so carry on.

Open `http://127.0.0.1:8080` and add an entry. Stop the server, start it again and the entry is still there. It is in `.records/@root.json`, beside a row or two of beet's own, which you can read, copy and, while the server is stopped, edit.

While you change the page, start it with `beet --server=http --watch` instead, or an edit shows only once you start it again.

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

There is no shared password to set. To let in only people you know, each needs an atproto account, ie the one they have on Bluesky. Keep the list under an account or a group, write `members` in place of `anyone`, and give the page a way to sign in: [Scenes](/docs/scenes#records) explains each, and it is a good deal more to set up than this page. `signed-in` doesn't do it: anybody may make an account, so it lets in whoever does.

## Where to go from here

- If each user should have a list of their own, or the buttons should work in a terminal too, [Scenes](/docs/scenes) has the list as beet's own scripts write it. On a web page those run in a browser runtime, which a package builds and ships.
- If the list needs a sidebar or more pages, [how to make a site from a folder of markdown](/docs/how-to/markdown-site) begins from the same folder.
