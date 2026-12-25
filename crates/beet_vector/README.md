# beet_vector

Pictures that move: typed shapes written as svg, the actions animating them, and the sound and words beside them. A document's run is played live or baked into a timeline, and one timeline is drawn as frames, written as an animated svg, played on a page and exported as a video.

This is the cheatsheet. Each type's own docs are its reference, a timeline's is `beet_scene`'s `timeline` module, [Timelines](https://beet.org/docs/timelines) explains the model and [How to animate a picture](https://beet.org/docs/animate-a-picture) walks the whole loop.

```jsx
<ShapeView size=[2, 2]>
	<CircleShape bx:ref="dot" radius=0.8 {(Transform{scale: [0, 0, 1]}, Fill{paint: "#006C4F"})}/>
</ShapeView>
<Sequence {RunOnReady}>
	<Tween field="Transform.scale" to=[1, 1, 1] duration="600ms" ease=EaseFunction::BackOut {ActionOf($entity:dot)}/>
	<Tween field="Fill.paint" to="#e69138" duration="400ms" {ActionOf($entity:dot)}/>
</Sequence>
```

```sh
beet render <package> --document=dot.bsx --accept=image/png --interval=200ms > sheet.png
```

## Shapes

| tag | fields | written as |
| --- | --- | --- |
| `<ShapeView>` | `size`, `min` (`-size / 2`) | `<svg>`, one whole picture |
| `<GroupShape>` | | `<g>` |
| `<RectShape>` | `half_size`, `round` | `<rect>` |
| `<CircleShape>` | `radius` | `<circle>` |
| `<EllipseShape>` | `half_size` | `<ellipse>` |
| `<LineShape>` | `vertices`, two | `<line>` |
| `<PolylineShape>` | `vertices` | `<polyline>` |
| `<PolygonShape>` | `vertices`, `round` | `<polygon>`, a `<path>` where rounded |
| `<PathShape>` | `data`, svg path data | `<path>` |
| `<TextShape>` | `text` | `<text>` |

- **The origin is the pivot.** A shape scales and turns about its own origin, so a part growing from its tip is drawn with the tip there and moved by `Transform.translation`. Y points down and a positive turn is clockwise.
- **Styled as a div is**, by rules, classes and tokens, or by the components `Fill{paint, opacity, rule}`, `Stroke{paint, width, cap, join, dash, ..}` and `Opacity`. A typed shape takes `class` and `id` and no svg attribute, so `fill=".."` on one is refused. With neither it is black with no stroke.
- **Placed** by its `Transform`, by the insets and `align-self` and `justify-self` against its view (`ShapePlacement`), or both.
- **Raw svg** mixes with shapes either way, its attributes tweened as `@fill`.

## Networks

`<NetworkView/>` draws the entities holding a component and the relationships between them, laid out the same for the same network every time (`GraphLayout`), beside a list that says the same for a terminal, a keyboard and a screen reader. [How to draw a network](https://beet.org/docs/how-to/network) builds one, and the type's docs list every field.

```jsx
<SchemaField name="view" schema="org.beet.vector#networkState"/>
<NetworkView title="Who knows whom" view=$prop:view nodes=["Person"] links=["Knows"]
	group=["Home.street"] kind="Tie.kind" certainty="Tie.status" certain=["seen", "said"]/>
```

- **A link** is any entity holding one of `links`, so a relationship on a node and one on a child of it, with room for a period and a source, read alike.
- **Past `limit` nodes** those sharing a `group` are drawn as one with their count.
- **Every choice is an address**: `NetworkState` is a prop, `RequestProps` reads it from the page's query, and each thing drawn links to another. The links are written by `RequestPropsBinding`, which any document can link to itself with.
- **`ComponentField`** (`beet_core`) reads a component's field by name, ie `Tie.since`, for any view over components it is told of.

### Stocks, loops and influence

Three more figures read a document's entities the same way, each a picture beside the same said as text. [How to draw stocks, flows and loops](https://beet.org/docs/how-to/system-diagrams) builds one of each.

| tag | draws | never |
| --- | --- | --- |
| `<StockFlowView/>` | stocks, the flows between them and across the boundary, and what each should close at over a period (`Balance`) | reads an unknown as zero, puts a difference down to a flow, or converts a unit |
| `<CausalLoopView/>` | what moves what, which way and how late, and each loop that makes (`LinkLoop`), competing explanations side by side | names a loop a sign of which is unknown |
| `<InfluenceView/>` | who can approve, fund, block or shape one decision | takes a perceived power, or one whose basis nobody says, for a formal one |

## Charts

`<Chart title unit>` around a table draws its figures, a line over periods and bars across categories, as svg on a page and as characters in a terminal.

| tag | fields | is |
| --- | --- | --- |
| `<Chart>` | `title`, `unit`, `kind`, `table`, `split`, `min`, `max` | a `<figure>` around the table or the entities it draws |
| `<ChartGroup>` | `name` | series drawn in a panel of their own |
| `<ChartSeries>` | `name`, `kind` | a series written as entities, in place of a table's column |
| `<ChartPoint>` | `period`, `value` | one of its figures |
| `{ChartDetail}` | `basis`, `source`, `link` | what a cell's or a point's figure rests on |

- **A mark is an entity**, a `ChartMark` on its shape and a `ChartMarkOf` the cell or point it shows, styled by `.chart-mark` in both forms.
- **A missing figure breaks the line** and is never a zero, whether its cell is blank or no row names its period.
- The rules it keeps are the `chart` module's docs, and [Charts](https://beet.org/docs/design/charts) shows each.

## Actions

Each acts on the entity its `ActionOf` names and passes when it is over, so all compose with `Sequence`, `Parallel`, `Race` and `Repeat`.

| tag | does |
| --- | --- |
| `<Tween field to duration ease from>` | changes one value, over `1s` by `CubicInOut` unless set, at once with `duration="0s"` |
| `<Tween field by ..>` | the same, `by` added to the value there |
| `<InsertInstance document props>` | adds an instance of a document as the last child, passing once built |
| `<RemoveEntity>` | removes the entity and all that goes with it |
| `<PlayAudio src gain fade_in fade_out>` | plays a wav of the package, passing at its end |
| `<EndInDuration duration>` | waits (`beet_action`) |

| a tween's `field` | its value |
| --- | --- |
| `Transform.scale`, `Transform.translation` | a list, `[1, 1, 1]` |
| `Transform.rotation:z` | degrees, passing a full turn, where `Transform.rotation` turns the shortest way |
| `Fill.paint`, `Stroke.width`, `CircleShape.radius` | any component's field |
| `@fill`, `@d`, `@transform` | an attribute, eased by the table on `SvgValue` |
| `PlayAudio.gain` | a fade of any shape |

`{Cues{cues: [Cue{start, end, text}]}}`, or `{Cues{src: "line.vtt"}}`, beside any action captions it, and `<Subtitles/>` shows them in the picture.

- **The newest change wins** and holds its end, and an interrupted one freezes its value where it was.
- **Bound or animated, never both.** A tween reads a prop as its `to`.
- **A bake refuses**, by name, a wait on a person, a network or an endless loop: the table on `TimelineBaker`.

## Forms

What a document's timeline is rendered as, by `beet render <package> --document=.. --accept=..`, or by a served route answering the same:

| accept | answers | params |
| --- | --- | --- |
| `image/png` | the frame at a time, or a labeled sheet for several times or an interval | `--time`, `--interval`, `--columns`, `--width`, `--height`, `--color-scheme` |
| `image/svg+xml` | the animated svg | `--svg-animation=smil\|css`, `--color-scheme` |
| `audio/wav`, `audio/ogg` | the mix down | |
| `text/vtt` | the cues | |

`beet export-video <package> --document=..` writes an mp4 (`beet-cli`'s README), needing `ffmpeg`. A frame's text, and a sheet's labels, are set only in a `<FontFace>` its scope declares, in a TrueType or OpenType cut, and refused with none.

Smil reads the same in an `<img>`, a page and a rasterizer. Css is the one to place inline on a themed page, its tones following the theme.

## Players

| tag | plays |
| --- | --- |
| `<StaticPlayer src folder>` | the files derived from `src` into `folder`, on a page with no runtime |
| `<InstancePlayer>` | the one `<Instance>` it holds, baked again as its props change |

Where the page has a runtime either plays from its baked timeline (`BakedPlayer`), on the `speaker` it names. `poster=PlayerPoster::Start` shows the first frame until played, in place of the last.

`beet_router` declares the files, each written by `<Derive/>` and named by `beet check` once stale:

| tag | writes |
| --- | --- |
| `<AnimatedSvgDerivation src folder animation scheme>` | `<stem>.svg`, a player's with `animation=SvgAnimation::Css` |
| `<AudioMixDerivation src folder>` | `<stem>.ogg` and `<stem>.vtt` |
| `<VideoDerivation src folder width height fps scheme>` | `<stem>.mp4` |
| `<ToneDerivation folder name pitch duration>` | `<name>.wav`, a short tone |
| `<SpeechDerivation text folder name>` | `<name>.wav` and `<name>.vtt`, a spoken line and its cue |

## In rust

`VectorPlugin` installs all of it. `TimelineBaker::bake_at` bakes a site and holds its `BakedTimeline`, which `TimelineRenderer` draws, `AnimatedSvg` writes, `AudioMixer::of_timeline` mixes, `Cues::of_timeline` reads and `VideoExport` encodes. A shape of your own implements `SvgShape`.

## Features

With none the crate is `no_std` and holds the svg values and `BakedTimeline`, on `beet_core` and `beet_scene`.

| feature | adds | umbrella |
| --- | --- | --- |
| `ui` | shapes, paints | `vector` |
| `graph` | `NetworkView`, `StockFlowView`, `CausalLoopView`, `InfluenceView` | `vector_graph` |
| `chart` | `Chart` | `vector_chart` |
| `action` | tweens, the live player, the baker | with `action` |
| `raster` | frames, sheets, `image/png` | `vector_raster` |
| `animated_svg` | `image/svg+xml` | `vector_animated_svg` |
| `static_player` | `StaticPlayer`, `InstancePlayer` | `vector_static_player` |
| `audio`, `player` | `PlayAudio`, cues, `audio/wav`, `text/vtt`, `BakedPlayer`, `Subtitles` | `vector_player` |
| `opus`, native | `audio/ogg` | `vector_audio` |
| `video`, native | `VideoExport` | `vector_video` |

## Testing

A frame is a pixel exact snapshot (`xpect_file_snapshot_as`) and two drawings agree by `xpect_agrees_with`. `just test-browser` checks the animated svgs and the players in headless Chromium, `just test-video` an export through `ffmpeg`, and `just test-vector-rig` the sound on this machine's virtual devices.
