+++
title = "Scripts"

[RouteMeta]
order = 2
visibility = "unlisted"
+++

# Scripts

A script adds behavior a scene has no words for, without recompiling anything. It is the middle layer of malleability, between editing a [scene](/docs/scenes) by hand and extending the engine with a [plugin](/docs/plugins). This page is about what a script is and what it may reach. [Teach it new words](/docs/tutorials/guestbook-scripts) writes several.

## A script is a scene

A script is not a second kind of file. It is an entity carrying `RunScript`, its program its own text and every descendant's, so it is stored, shared, edited and versioned exactly as any other scene. A javascript document is one such entity with its source as its text. In markup it is HTML's own `<script>` marked `bx:run`, a script run by beet rather than by a browser, so it works in a terminal and on a server as on a page, its body raw text by HTML's own rule and what it may reach a sibling spread:

```jsx
<script bx:run {ScriptConfig{read:["com.example.guestbook#*"]}}>{
	const [entry] = await world.entities('com.example.guestbook#visits');
}</script>
```

A route that is a script is one tag:

```jsx
<ScriptRoute path="greet" script="'hello ' + (input.params.name ? input.params.name[0] : 'stranger')"/>
```

Every script is an async function body, written as an arrow function's is: one expression answers with its value, and several statements are a block in braces, `{ .. }`, answering with `return`. It receives its `input`, and its answer is a string as plain text and anything else as JSON. An event on a page is a script of the same kind, `<script bx:event:click>` as a child of the element it answers for, so a saved page keeps its handlers and none of them is part of what the page shows. `bx:event:click="target.with_field('count', count => count + 1)"` is sugar for exactly that child, and `bx:event:<event>` for any other event. In a browser an event's script that only reads and writes its user's values runs with no wasm loaded, which [runtime tiers](/docs/runtime-tiers) specifies.

## No authority of its own

A script runs in QuickJS, or in a page whose runtime was built without it, in a worker the browser itself walls off. Either way there is nothing of the host to reach for. It has no filesystem, no network and no environment, and it never holds the world. It reaches the world only by asking, one call at a time, over a channel the host serves and can refuse:

```js
const found = await world.entities('com.example.guestbook#visits');
const counter = found.length ? found[0] : await world.spawn({ 'com.example.guestbook#visits': 0 });
await world.insert(counter, 'com.example.guestbook#visits', (await world.get(counter, 'com.example.guestbook#visits')) + 1);
```

`ScriptConfig` names what a script may read and write, by component name or by pattern, and the bridge enforces it rather than the script. A refused call arrives as an error where the call was made, so the script can catch it and carry on, and `world:false` withholds the world entirely, leaving a script that is provably a pure transform of its input. A script that never finishes is stopped at its time limit, ten seconds unless its config says otherwise. This is what lets a script be untrusted and useful at the same time, and why a script you did not write gets a shorter list.

A script file is the exception, for the browser alone:

```html
<script src="/scripts/tree.js"></script>
```

It runs in the page itself and has all the page's access, its storage and its network included, so it is part of the package its author vouches for, and one of another site runs only where the router serving the page declares that site (`<Router {AllowedHosts{hosts:["example.org"]}}>`). Nothing else runs in a page. A document holding an inline `<script>`, an `onclick` or any other `on*` attribute, a `javascript:` address or a `srcdoc` doesn't compile, and the refusal says what to write instead. Every page is answered with a `Content-Security-Policy` saying the same to the browser, so one that arrived some other way, ie in a record, never runs either.

A drawing is the plainest pure transform. A drawing script is a classic script defining one global, each call taking `input = { props, ...resources }` and answering text or files by path, with no knobs or defaults of its own. `<ScriptPicture/>` shows the svg one draws of the props of the document it sits in, redrawn as they change, and `<ScriptDerivation/>` writes the files the same script draws into its output folder, a folder of the package, so the logo a page shows and the logo the site publishes come from one file, and a page names a drawn file (`<InlineSvg src="assets/logo/page/logo-light.svg"/>`) before the first derive writes it. A named resource is read from where the declaration sits, so `ThemeTones` are the tones of the theme its subtree wears:

```jsx
<ScriptPicture src="scripts/logo.js" call="BeetLogo.svg" resources=["ThemeTones"] alt="The beet logo"/>
```

## New words

A scene can mint a component type the engine never shipped:

```jsx
<DynamicComponent name="com.example.guestbook#visits" schema="u64"/>
```

The declaration is part of the scene, so a saved and reloaded scene still has the word. The schema is its meaning, so a write of the wrong shape is refused the same way a write outside the grant is, where the call was made.

A package's documents can use the word as well. Declared in the entry, with a schema naming its fields:

```jsx
<DynamicComponent name="com.example.guestbook#guest" schema='{
	"type": "object",
	"properties": {"visits": {"type": "integer"}}
}'/>
```

each document writes its own in frontmatter, under the last part of the name:

```md
+++
title = "Ada"

[Guest]
visits = 3
+++
```

A value the schema refuses fails the document as it compiles, and a `<FolderIndex/>` sorts, filters and narrows by its fields as by any other.

## Where the layer ends

A script cannot hold authority, and durable storage, a network connection and a device are authority. The word for each is compiled, and the scene addresses it with the same tag it would use for any other component. Beet ships the usual ones, so a scene [keeps what is written in it](/docs/how-to/shared-list) with a store it names and no Rust, and one that beet has no word for is a [plugin](/docs/plugins).
