+++
title = "How to change what a list keeps"
description = "Rename, split, require or stop keeping a field of a list people already use, without losing what they wrote."

[RouteMeta]
visibility = "unlisted"
+++

# How to change what a list keeps

This guide shows you how to change the fields of a list that already holds entries, while somebody may still have the old page open. It carries on from [how to share a list between devices](/docs/how-to/shared-list), and its examples are of the list made there.

Beet doesn't rewrite what is saved when you change a `<Collection>`. What is saved is read by its field names, so:

| You | An entry saved before |
| --- | --- |
| add a field | reads that field's `default` |
| make a field `required` | stays as it is, and can still be changed |
| take a field out | keeps what it held, which a page no longer shows |
| rename a field | is as if you took the old one out and added the new one, so the new name reads empty |
| take a word out of an `<EnumField>`, or change a field's kind | keeps what it held, and takes no change until that field is set to something it allows |

A server you start on your own folder says which of these left entries behind, a line for each field with how many entries, at every start until you have put them right:

```txt
200 entries of `org.example.bug` hold `title`, which is no longer one of its fields: no page shows it, and it is still answered to whoever may read the list
```

`beet check .` says the same before you start it, as long as the entries are kept on that machine. Nothing is lost and nothing stops. Going back to an older version of your files is the same change the other way, and says the same.

## Before you start

Stop the server and copy the folder it keeps the entries in. Keep the server stopped while you edit.

```sh
cp -r .records records-before
```

To go back at any point, stop the server and put back your files and, if you changed the entries themselves, this copy.

## Rename a field

Leave its name alone and change the words people read. `title` can be shown as "Summary" in the form and the list, and nothing saved has to change:

```jsx
<label>Summary <TextField name="title" required autocomplete="off"/></label>
```

## Split a field, or replace it

Add the new fields beside the old one and leave the old one declared:

```jsx
<StringField name="where"/>
<StringField name="page"/>
<StringField name="browser"/>
```

Have the form fill in the new ones, and the list show an entry by whichever it has:

```js
const where = ({ page, browser, where }) => page ? `${page}, ${browser}` : where;
```

A page somebody opened before the change goes on writing `where`, and the new page still shows it.

## Make a field required

Ask for it on the page first, with `required` on its box in the form. Once nobody has the old page open, write `required` on the field as well. From then on a new entry without it is refused, and an old page with no box for it could add nothing at all.

Old entries aren't asked for it, so the page still has to show one that lacks it.

An `<EnumField>` and a number each say what is saved when nobody answers: `required`, so an entry without it is refused, or the `default` to save. A list with one that says neither doesn't start. Nothing later tells a `default` apart from a choice, so if the difference matters, require the field from the start or give it a word of its own:

```jsx
<EnumField name="severity" variants=["unsaid", "annoying", "bad", "broken"] default="unsaid"/>
```

## Stop keeping a field

Take it out of the form and the list first, and leave it declared until nobody has the old page open, since the old page is refused once it sends a field that isn't declared. Then take its line out of the `<Collection>`.

What was written in it is still saved, and `listRecords` still answers it to anybody who may read the list. To be rid of it, stop the server and take it out of the file, here with Python:

```sh
python3 - <<'EOF'
import json
path = '.records/@root.json'
tables = json.load(open(path))
for entry in tables['org.example.bug'].values():
    entry.pop('notes', None)
json.dump(tables, open(path, 'w'), indent=2)
EOF
```

## See that it worked

Start the server and count the entries, each beside what it holds:

```sh
beet xrpc/org.beet.records.listRecords --collection=org.example.bug
```

Then ask everybody with the page open to load it again. Until they do, they can still tick an entry, and a change their page can no longer make is refused and said on it, with what they typed left in the form.
