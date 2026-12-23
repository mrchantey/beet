+++
title = "Timelines"
description = "Why a run of actions becomes data in beet, and what a scene, a picture and an editor each gain from it."

[RouteMeta]
visibility = "unlisted"
+++

# Timelines

A scene says how things are. A timeline says what happened to them: at this moment a leaf began growing, at that one a sound was called, later a branch was removed. It is a list of moments, each holding the edits that began then, and with the scene it was made against it answers one question exactly, what did everything look like at this instant?

This page is about why beet keeps time that way. To make something move, follow [How to animate a picture](/docs/animate-a-picture). The words are defined in the [glossary](/docs/glossary), and the exact rules live with the code, in the [scene crate](https://docs.rs/beet_scene) for timelines and the [vector crate](https://docs.rs/beet_vector) for pictures.

## Written as a program, kept as data

There are two natural ways to describe an animation. One is a program: grow this, then color those together, then turn the whole thing. The other is a chart, with a row for every value and marks along it. A program is good to write, since a sequence, a loop and a branch are how people already think about order, and moving one step moves everything after it. A chart is good to use, since any moment can be read straight off it.

Beet takes the program for authoring and makes the chart from it. The steps are ordinary [actions](/docs/scenes), the same ones that run a server route or a robot, so a tween sits in a `<Sequence>` beside anything else that takes time. Running them produces the timeline, and nobody edits that by hand.

```mermaid
flowchart TD
    document["a document, its scene and its actions"] --> clock{"which clock"}
    clock -->|"real time"| live["played live"]
    clock -->|"one that never waits"| timeline["a timeline"]
    timeline --> frames["any instant, as an image"]
    timeline --> svg["an animated svg"]
    timeline --> media["a sound file and captions"]
    timeline --> video["a video"]
```

The difference between the two paths is only the clock. Playing live, a tween waits for time to pass. Baking, the clock jumps straight to the next thing that matters, so a minute of animation is worked out in far less than a minute, and the timeline that comes out is what a live run would have done.

## An edit, never a frame

A leaf growing for 600ms is one edit: from this scale to that one, over this long, along this curve. It is not thirty six frames. That keeps a timeline small, and it means the timeline has no frame rate. A video asks it for sixty instants a second and a frame sheet asks for five in total, both from the same data.

It is also what lets a picture travel. A browser already knows how to ease a value along a curve, so an animated svg carries each edit as an animation of its own and plays with no script and no wasm. Had the timeline been a stack of frames, the svg would have to be one too.

## Any instant, in any order

Because a timeline is a pure function of time, there is no playing forward to reach the middle. Dragging a slider back is the same work as dragging it forward, and an instant asked for twice is the same twice. Tests lean on this: a frame at 450ms can be compared pixel by pixel, on any machine, with nobody waiting 450ms for it.

The cost is that a timeline can only hold what was settled in advance. A run that waits for a person to press a button, or for an answer from a network, has no single length, so baking refuses it and says which action was waiting. Such a run is still perfectly good live. A loop with no end is refused for the same reason. A picture meant to travel is written to finish.

## One value, bound or animated

A picture often has settings, a color or a size its author can change. A value like that follows its setting at once, while a tweened value follows time, and one value cannot do both. So a picture lets a tween read the setting as its destination: grow to whatever size was chosen. Change the setting and the timeline is baked again, which is how the [logo designer](/docs/design/logo) plays a splash that keeps up with the knobs beside it.

## The same shape for undo

Nothing above is particular to pictures. An editor changing a scene also produces edits at moments, so the scene editor keeps its history as a timeline. Undo is the scene an edit earlier and redo is the scene an edit later, worked out by the same sampling that draws a frame. An animation and an editing session turn out to be the same kind of thing, what happened to a scene and when.
