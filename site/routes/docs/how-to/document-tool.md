+++
title = "How to build a tool from a document"

[RouteMeta]
visibility = "unlisted"
+++

# How to build a tool from a document

This guide shows you how to turn a document with fields into a small interactive tool: a page listing its designs, a form editing the open one and the document drawing it as it changes, with your users' own designs saved beside the ones your package publishes. It needs no Rust and no page logic. The [scenes](/docs/scenes) page explains the fields, records and drafts it stands on.

## Declare what the tool edits

Write the document the tool is about. Its fields are what a user edits, and its body draws them as props:

```html
<!-- Card.bsx -->
<StringField name="title" default="untitled"/>
<U8Field name="count" default=3/>
<p>card {$prop:title} x{$prop:count}</p>
<slot/>
```

If the drawing needs more than markup, call a script from the body with `<ScriptPicture src="scripts/card.js" call="Card.svg" alt="The card"/>`, its function taking `{ props }` and answering an svg. The fields hold every default, so the script holds none.

If the fields are shared with other documents, keep them in a document of their own and declare it as the drawing document's root:

```html
<!-- Shape.bsx -->
<StringField name="label" default="new"/>

<!-- Badge.bsx -->
<DocumentField document="./Shape.bsx"/>
<p>badge {$prop:label}</p>
```

A design is any value the fields describe, so a single unnamed field makes each design a scalar, and a `<ListField>` makes each design a list. A user's own designs are records, which hold named fields, so a scalar or list design lives in the package's files alone, each user's change a patch over one: skip the collection below, or name the value as a field.

## Publish starting designs

Put each design your package ships in a folder as a JSON file naming the document whose fields it is a value of, ie `cards/default.json`:

```json
{"schema":{"Ref":{"Document":"Card.bsx"}},"value":{"title":"first","count":5}}
```

The tool opens `default` where the url names none, so publish one under that name. Where a shared schema shapes the design, name that document instead, ie `Shape.bsx`.

## Let users keep their own

Declare a collection for your users' designs in `main.bsx`, its fields the document's:

```html
<Collection name="org.beet.test.card" key="any" fields="Card.bsx"/>
```

Designate where a user's records are kept, or they last only as long as the session. In a browser that is its storage:

```html
<LocalStorageStore store_name="cards" {(JsonTableStore, UserTableStore)}/>
```

Skip the collection if the tool only edits the published designs: a user's change to one is still saved, as their patch over the file.

## Give the tool a page

Place a `<Designer>` on a page, naming the document, the folder and the collection:

```html
<main>
	<Designer document="Card.bsx" presets="cards" collection="org.beet.test.card"/>
</main>
```

That is the whole tool. It lists the published designs beside the user's own, opens one into a form generated from the fields, draws it with the document's own body, and offers save, save as new, discard, reset, rename, revert and delete as each design allows.

If the document's fields come from a shared document, name it with `fields`:

```html
<Designer document="Badge.bsx" fields="Shape.bsx" presets="badges" collection="org.beet.test.badge"/>
```

If two designers share a page, give each its own url param with `select`, which defaults to `design`. If the first design opened should be another, name it with `open`.

## Add the page's own extras

Put anything else the page wants inside the `<Designer>`. Children of the default slot are drawn by the open design's props where the document places its `<slot/>`, so `{$record:..}` reads the design there:

```html
<Designer document="Card.bsx" presets="cards" collection="org.beet.test.card">
	<span>extra {$record:title}</span>
	<Button slot="actions" variant=ButtonVariant::Outlined action>Share</Button>
	<ComponentInspector slot="panel" component="Theme"/>
</Designer>
```

A child with `slot="actions"` sits beside the draft's verbs, and one with `slot="panel"` below the editor.

## Commit designs into the package

If you are the package's author, serve it from its source with `<ServeRecords/>` in its router, beside `<ServePackage/>`. Each design then offers commit, which writes it into its file under the folder, or as a new file under the name typed above the form, for you to commit with git. A visitor never sees the commit.

The logo page at `site/routes/docs/design/logo.bsx` is a working tool built this way, and [designing stickers](/docs/tutorials/sticker-designer) builds one from an empty directory.
