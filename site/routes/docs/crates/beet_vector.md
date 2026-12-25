+++
title = "beet_vector"

[RouteMeta]
visibility = "unlisted"
+++

# beet_vector

`beet_vector` holds the math of vector graphics, the shapes a picture is made of and the actions that change them over time. A tween is an action changing one value, ie a scale easing from nothing to full size over 600ms, so it composes with every other action, plays live in a runtime and bakes into a timeline, the data [beet_scene](/docs/crates/beet_scene) samples at any instant without running anything.

It holds nine things:

- **Primitives**: the paths, transforms and lengths svg writes as text, each able to become another of its kind, and what lies between two attribute values.
- **Shapes**: geometry styled and placed by [beet_ui](/docs/crates/beet_ui)'s style system, written as svg.
- **Charts**: a table's figures, or a scene's, drawn as a line, bars or steps, as shapes on a page and as characters in a terminal.
- **Networks**: a document's entities and the relationships between them drawn as shapes, laid out the same every time, beside a list that says the same, and the diagrams of a system: stocks and the flows between them with what each should close at, causal loops, and who can move a decision.
- **Tweens**: actions changing a value on their clock, the actions inserting an instance of a document and removing an entity, the live player writing them each frame, and the baker running a document's actions at once into its timeline.
- **Frames**: one instant of a timeline drawn to pixels, or a sheet of several, which is how `beet render --accept=image/png` draws a picture.
- **Audio**: a clip played as an action, its fades changes of its gain, and the cues beside whatever they caption, mixed live on a declared speaker and mixed down from a baked timeline by one mixer, which is how `beet render --accept=audio/wav` writes a document's sound, `--accept=audio/ogg` the same sound compressed and `--accept=text/vtt` its subtitles.
- **Player**: a document's picture and sound played together, as its derived files on a page with no runtime (`<StaticPlayer/>`) and sampled from its baked timeline where the page has one, or an instance played beside the controls editing it (`<InstancePlayer/>`).
- **Video**: a document's timeline exported as an mp4 with its sound and subtitles, each frame drawn as a png frame is and encoded by `ffmpeg`, which is how `beet export-video` writes one.

[How to animate a picture](/docs/animate-a-picture) makes one from start to finish, [Charts](/docs/design/charts) shows each kind of chart, [How to draw a network](/docs/how-to/network) draws how things relate, [How to draw stocks, flows and loops](/docs/how-to/system-diagrams) what a system does, [Timelines](/docs/timelines) explains the model beneath it, and the reference is the [crate README](https://docs.rs/beet_vector).
