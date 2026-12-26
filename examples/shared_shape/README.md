# Shared shape

One shape written once and used by two packages: `todos` offers its todo item under a def id, and `planner` takes it by that id, with its labels and its bounds.

- `todos/TodoItem.bsx`: the item, an ordinary document with fields
- `todos/main.bsx`: offers it as `org.beet.beetmania.todoList#item`, and keeps lists of it
- `planner/Day.bsx`: a day whose first job is an item
- `planner/main.bsx`: keeps days, each edited on the page `planner/planner.bsx`

The [how-to](../../site/routes/docs/how-to/share-a-shape.md) walks through it, and `tests/records.rs` runs it: the item gains a field in the scene editor, `todos` is released, and `planner` draws the item's form with no network.

`planner` reads the shape from the lexicon `todos` publishes, so it compiles once the account `beetmania.beet.org` has released `todos`.
