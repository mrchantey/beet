+++
title = "How to draw a network"
description = "Draw how things relate from the relationships that already hold them, on a page, as a picture and as a list, with a link to every view of it."

[RouteMeta]
visibility = "unlisted"
+++

# How to draw a network

This guide shows you how to draw the entities of a package and the relationships between them as a network, on a page anyone can link into. You need a runtime of your own, since the components are yours, with beet's `vector_graph` feature ([Plugins](/docs/plugins) makes one).

## Say what a node and a link are

A node is any entity holding a component you name, and a link any entity holding a relationship you name. Register both:

```rust
/// Someone living on a street.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Neighbor {
	name: SmolStr,
	street: SmolStr,
}

/// Knows another neighbor.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = KnownBy)]
struct Knows(Entity);

/// Who knows this one.
#[derive(Debug, Component)]
#[relationship_target(relationship = Knows)]
struct KnownBy(Vec<Entity>);

/// What is known of a link.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct Tie {
	kind: SmolStr,
	status: SmolStr,
	source: SmolStr,
}
```

## Author them

Where a link is only that, put it on the node. Where something is known of it, ie how sure it is or who said so, give it an entity of its own beneath the node it starts at:

```jsx
<!-- in main.bsx, inside the <Router> -->
<Neighbor name="Ada" street="Hill" {Knows($entity:bo)}>
	<Entity {(Knows($entity:cy), Tie{kind: "lent to", status: "said by one", source: "https://example.com/minutes"})}/>
</Neighbor>
<Neighbor bx:ref="bo" name="Bo" street="Hill"/>
<Neighbor bx:ref="cy" name="Cy" street="Quay"/>
```

## Draw them

Write a document taking the view as a prop, so its address can hold it:

```jsx
<!-- widgets/Neighbors.bsx -->
<SchemaField name="view" schema="org.beet.vector#networkState"/>
<NetworkView title="Who knows whom" view=$prop:view
	nodes=["Neighbor"] links=["Knows"]
	label="Neighbor.name" group=["Neighbor.street"]
	kind="Tie.kind" certainty="Tie.status" certain=["seen", "said by one"]
	detail=["Tie.source"]/>
```

Then show it on a page that reads the request:

```jsx
<!-- in main.bsx, inside the <Router> -->
<Route path="neighbors" {PrefabPage}>
	<template>
		<Instance document="widgets/Neighbors.bsx" {RequestProps}/>
	</template>
</Route>
```

Open `/neighbors`. Each node, line and group is a link, and what it opens is the address: `?view.select=ada` shows Ada, `?view.around=ada` Ada with her neighbors alone, and `?view.without=ada` what would be cut off were she gone. Beneath the picture is the same as a list, which is what a terminal and a screen reader get.

## Fit it to your data

- If you have more than 40 nodes, set `group`: those sharing its value are drawn as one until opened. Raise or lower the number with `limit`.
- If a group opens to more than that, name a second field, `group=["Neighbor.street", "Neighbor.trade"]`: it is drawn by that one, each of those opening in turn.
- If a link is not beneath the node it starts at, name the relationship leading to that node with `from`.
- If two nodes share a name, name a field that tells them apart with `key`, or which is `bo` and which `bo-2` may change.
- If you want a kind or a certainty to look its own way, write a rule on its class, `kind-lent-to` or `certainty-said-by-one`.

Refer to [`NetworkView`](https://docs.rs/beet_vector/latest/beet_vector/prelude/struct.NetworkView.html) for every field.
