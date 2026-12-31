+++
title = "A designer for your package"

[RouteMeta]
visibility = "unlisted"
+++

# A designer for your package

In this tutorial we will build a sticker designer: a page listing sticker designs, a form editing the open one and a picture of it redrawn as you type, with designs of your own saved beside the ones the package ships. By the end you will have a working tool made of one document, one small script and one page, with no Rust anywhere.

You need only the `beet` binary, installed as in [a guestbook from a scene](/docs/tutorials/guestbook-scenes).

## Describe a sticker

Make a directory for the package and move into it:

```sh
mkdir stickers
cd stickers
```

A sticker has two knobs, how many sides it has and its hue. Create `Sticker.bsx` with this in it:

```html
<U8Field name="sides" min=3 max=12 default=5/>
<U16Field name="hue" max=359 default=140/>
<p>A sticker of {$prop:sides} sides at hue {$prop:hue}</p>
```

The first two lines are fields, the knobs, each with its default. The last line is the body, which draws whatever the knobs hold.

Now create `main.bsx`, serving the sticker as a page:

```html
<CallOnReady {CliServer}>
<Router>
	<Route path="/" {ScenePage{document:"Sticker.bsx"}}/>
</Router>
</CallOnReady>
```

Run it:

```sh
beet
```

```text
INFO Get / -> 200 OK in 3 ms
A sticker of 5 sides at hue 140
```

Notice that the page shows the defaults. Nothing passed the sticker any values, so every knob holds the one its field declares.

## Draw it

Words are a poor sticker. Create `scripts/sticker.js`, a script that draws a polygon from the two knobs:

```js
// A regular polygon of `sides` corners, filled in `hue`.
const Sticker = (() => {
	function svg(input) {
		const { sides, hue } = input.props;
		const corners = Array.from({ length: sides }, (_, index) => {
			const angle = (2 * Math.PI * index) / sides - Math.PI / 2;
			return `${50 + 40 * Math.cos(angle)},${50 + 40 * Math.sin(angle)}`;
		});
		return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><polygon points="${corners.join(" ")}" fill="hsl(${hue} 70% 50%)"/></svg>`;
	}
	return { svg };
})();
```

Then add one line to `Sticker.bsx`, above the paragraph:

```html
<ScriptPicture src="scripts/sticker.js" call="Sticker.svg" alt="The sticker"/>
```

Run `beet` again:

```text
INFO Get / -> 200 OK in 10 ms
![The sticker](data:image/svg+xml;base64,PHN2ZyB4bWxucz0i…)
A sticker of 5 sides at hue 140
```

The picture arrives as an image, which a terminal prints as its alt text and its data. Notice that the script holds no defaults and draws nothing of its own accord: it is handed the knobs, `input.props`, and answers an svg.

## Ship two designs

A design is a value of the sticker's knobs. Make a folder called `stickers` and put the package's first design in `stickers/default.json`:

```json
{
	"schema": { "Ref": { "Document": "Sticker.bsx" } },
	"value": { "sides": 5, "hue": 140 }
}
```

Add a second, `stickers/square.json`:

```json
{
	"schema": { "Ref": { "Document": "Sticker.bsx" } },
	"value": { "sides": 4, "hue": 30 }
}
```

Each file names the document whose knobs it holds, so beet checks it against them.

## Give it a designer

Create `designer.bsx`, a page holding nothing but a designer over the sticker:

```html
<main>
	<h1>Stickers</h1>
	<Designer document="Sticker.bsx" presets="stickers"/>
</main>
```

In `main.bsx`, point the route at the new page, and add a terminal server beside the command line one:

```html
<CallOnReady {(CliServer, TuiServer)}>
<Router>
	<Route path="/" {ScenePage{document:"designer.bsx"}}/>
</Router>
</CallOnReady>
```

Run it on the terminal surface:

```sh
beet --server=tui
```

The sticker's picture and words sit on the left. On the right are the designs, `default` and `square`, each marked `upstream`, and below them a form with a box for each knob.

Click into the `Hue` box, press Backspace once and type `5`, so it reads `145`, then press Tab. The sentence on the left now reads `A sticker of 5 sides at hue 145`, the picture turns a little bluer, and the `default` row is marked `unsaved`. Click `Discard` and the sticker goes back to 140.

Notice what you did not write: the list, the form, the buttons and the redrawing all came from the one `<Designer>` line, built from the fields in `Sticker.bsx`.

Click `Open square`. The square sticker opens and the form follows it. Press Ctrl-C to leave.

## Keep designs of your own

Saving a design under a name of its own needs somewhere to keep it. Add two lines to the top of `main.bsx`, a collection for your designs, its fields the sticker's, and a store keeping them in the directory:

```html
<Collection name="org.example.sticker" key="any" fields="Sticker.bsx"/>
<CallOnReady {(CliServer, TuiServer)}>
<JsonTableStore path=".records" {UserTableStore}/>
<Router>
	<Route path="/" {ScenePage{document:"designer.bsx"}}/>
</Router>
</CallOnReady>
```

Name that collection in the designer:

```html
<Designer document="Sticker.bsx" presets="stickers" collection="org.example.sticker"/>
```

Run `beet --server=tui` again. You may see a warning first, that `org.example.sticker` is under no account this package declares. As it says, that matters only once the package is published, so carry on. Open `square`, click into its `Hue` box and type a `0`, so it reads `300`, press Tab, type `dusk` into the `Design name` box and click `Save as new`. A third row appears, `dusk`, marked `created`.

Press Ctrl-C, and run it once more. `dusk` is still there, saved in `.records`, and opening it shows the purple square you made.

## What you built

You have built a designer from a document with two fields, a ten-line script and a page of four lines. It lists the package's designs beside your own, edits one in a draft you save or discard, and redraws it as you type, on any surface beet renders to.

To shape one for your own package, [how to build a tool from a document](/docs/how-to/document-tool) covers shared schemas, the page's own extras and committing designs into the package, and [scenes](/docs/scenes) explains the fields, records and drafts underneath.
