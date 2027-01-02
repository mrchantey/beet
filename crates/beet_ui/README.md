# beet_ui

Builds user interfaces as Bevy entity trees. The same tree can render to HTML, the browser DOM, or a character-cell terminal.

A node composes ordinary ECS components. An [`Element`] names a tag, [`Value`] represents text or an attribute value, and the `Attributes` relation connects an element to its attributes. A node may hold both an element and a value, a value may have children, and an empty node is a fragment.

```rust
# use beet_ui::prelude::*;
# use beet_core::prelude::*;

let my_node = World::new().spawn((
	Element::new("p"),
	// attribute nodes are attached via the Attributes relation
	related!(Attributes[
		(Attribute::new("style"), Value::new("color: pink"))
	]),
	// children can carry Element or Value components
	children![
		Value::new("Hello world!")
	]
));
```

## Rendering

Renderers walk the entity tree. The HTML renderer writes markup, the terminal renderer paints character cells, and the browser renderer paints the DOM and patches it as the world changes.

## Input

Each interactive renderer delivers its input as the same renderer-agnostic events (`PointerDown`/`PointerUp`, `Focus`, a control's `Value`, `Submit`), so a widget never knows which surface it is on: the terminal bridges its bytes through bevy's input messages and a hit test, the browser delegates the document's events to the painted entities (`DomInputPlugin`).

## Views

A `View` is an element showing something that lives outside its page, a program's character cells or a window's pixels, on a terminal and a surface of pixels alike. Its subject outlives the page, and takes its keys and pointer from the one view holding its lease. The `view` module docs hold the contract a new kind of subject meets.

## Authoring

Trees are written with the `rsx!` macro, and reusable widgets with `#[template]` function components used as capitalized tags. Styling uses semantic `Classes` resolved by a rule set rather than stringly-typed class names.

[`Element`]: https://docs.rs/beet_ui/latest/beet_ui/prelude/struct.Element.html
[`Value`]: https://docs.rs/beet_core/latest/beet_core/types/enum.Value.html
