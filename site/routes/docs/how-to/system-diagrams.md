+++
title = "How to draw stocks, flows and loops"
description = "Draw what a system holds, what moves what within it and who can move a decision, from the entities that already say so."

[RouteMeta]
visibility = "unlisted"
+++

# How to draw stocks, flows and loops

This guide shows you how to draw three diagrams of one system from a package's own entities: what it holds and what flows through it, what moves what, and who can move a decision about it. You need a runtime of your own with beet's `vector_graph` feature, its components registered as [How to draw a network](/docs/how-to/network) registers them.

## Check that the numbers add up

Give each stock what it opened with and each flow how much it moved, with a relationship to the stock it leaves, the stock it fills, or both. One with a single end crosses the boundary of the system:

```jsx
<Store bx:ref="dam" name="The dam" unit="ML" opening=40 closing=45/>
<Release name="Rain" amount="12" year="2024" {FilledInto($entity:dam)}/>
<Release name="Supply" amount="8" year="2024" {DrawnFrom($entity:dam)}/>
<Release name="Evaporation" amount="2" year="2024" {DrawnFrom($entity:dam)}/>
```

Then draw a period of them:

```jsx
<StockFlowView title="The dam" during="2024"
	stocks=["Store"] flows=["Release"] from="DrawnFrom" to="FilledInto"
	label=["Store.name", "Release.name"] unit=["Store.unit"] period=["Release.year"]
	opening="Store.opening" closing="Store.closing" amount="Release.amount"/>
```

The dam should close at 42, so the 45 reported is shown with 3 unexplained. If you do not know how much a flow moved, leave its amount out: it is drawn dotted, and the balance says it is incomplete rather than reading it as nothing.

## Show what moves what

Give each link a sign, `+` where both ends move the same way and `-` where they move opposite ways, and a delay where it acts late:

```jsx
<Factor bx:ref="queue" {(Name("Queue"), Moves($entity:wait), Effect{sign:"+"})}/>
<Factor bx:ref="wait" {(Name("Wait"), Moves($entity:queue), Effect{sign:"-", delay:"a month"})}/>
```

```jsx
<CausalLoopView title="Why the queue settles" nodes=["Factor"] links=["Moves"]
	sign="Effect.sign" delay="Effect.delay" explanation="Effect.account"/>
```

This draws one balancing loop, `B1`. If you do not know a sign, leave it out: the loops through it are listed without a kind, naming the link that would decide it.

If people explain the same thing differently, name the explanation on each link that is part of only one. Each is drawn beside the others over one layout, and a link naming none is in all of them.

## Show who can move a decision

Give each power its kind and whether it is held formally or only perceived:

```jsx
<Choice bx:ref="hall" {Name("Repair the hall")}/>
<Person {(Name("Bo"), Sways($entity:hall), Power{kind:"approve", basis:"formal"})}/>
<Person {(Name("Ada"), Sways($entity:hall), Power{kind:"shape", basis:"perceived"})}/>
```

```jsx
<InfluenceView title="Who can move this" decisions=["Choice"] holders=["Person"]
	powers=["Sways"] kind="Power.kind" basis="Power.basis"/>
```

Everyone known is in the column of what they can do, `approve`, `fund`, `block` or `shape`, and a column with nobody in it says so. If your kinds are others, name them in `kinds`.

## Link to one part of it

If a page is to open with a stock, a loop or a decision chosen, take `select` as a prop of the document, `<StringField name="select"/>` and `select=$prop:select`, and spread `RequestProps` on its instance as the network's page does. Each thing drawn is then a link, ie `?select=b1`.
