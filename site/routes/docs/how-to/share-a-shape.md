+++
title = "How to share a shape between packages"

[RouteMeta]
visibility = "unlisted"
+++

# How to share a shape between packages

This guide shows you how to write a shape once, publish it under an id, and use it from another package with its labels, bounds and defaults. A shape is what a document's fields declare, and the package using it needs neither the first package's source nor a dependency on it. The [scenes](/docs/scenes) page explains fields and collections, and `examples/shared_shape` holds both packages below, `todos` and `planner`.

## Write the shape

Declare the fields in a document of their own:

```html
<!-- todos/TodoItem.bsx -->
<StringField name="title" label="What to do"/>
<U8Field name="effort" label="Effort" min=1 max=5 default=1/>
```

A shape is an object, so name each field.

## Offer it under an id

Name the document in your entry with a `<SchemaDef>`:

```html
<!-- todos/main.bsx -->
<SchemaDef name="org.beet.beetmania.todoList#item" document="TodoItem.bsx"/>
<Collection name="org.beet.beetmania.todoList" key="tid">
	<StringField name="title"/>
	<ListField name="items"><DocumentField document="TodoItem.bsx"/></ListField>
</Collection>
```

The id is a lexicon's name, `#` and the shape's name within it. The lexicon is named under your account's authority, as a collection is, so another account cannot offer a shape in your name. It may be a collection's own, as here, or a name used for shapes alone.

Within the package, go on naming the document. Every place that does is published as a reference to the id.

## Publish it

Publish the package, whose entry names `publish` among its routes as [the guide to it](/docs/how-to/publish-a-package) shows:

```sh
beet publish todos --account=beetmania.beet.org
```

Its lexicons are published with it, the shape among them, for any AT Protocol tool to read. From then on its fields only grow, since other tools hold values and rules read from it. Adding an optional field is allowed. A release that narrows a field, widens one or makes one optional is refused, naming the field: give the change a field of its own.

## Use it from another package

Name the id where you would name a document or a type:

```html
<!-- planner/Day.bsx -->
<StringField name="day" label="Day" default="Monday"/>
<SchemaField name="first" label="First job" schema="org.beet.beetmania.todoList#item"/>
<p>{$prop:day} starts with {$prop:first.title}, effort {$prop:first.effort}</p>
```

A form over `Day.bsx` draws the item as `todos` wrote it: "What to do" above its text, and "Effort" as a slider from 1 to 5.

Compiling reads the shape from the lexicon and keeps it in the package record, so a runtime of `planner` needs no network to use it. Compile again to take a newer version. With no network a compile keeps the copy it last read and warns, and one that has never read the shape is refused, naming the id.
