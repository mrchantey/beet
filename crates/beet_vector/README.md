# beet_vector

Timelines, typed shapes and the svg they write. A path or a transform is a value, a timeline is every change to such values, whose every instant can be computed without running anything, and a shape is geometry styled and placed by `beet_ui`'s style system. A fraction and an ease written as bezier pieces live in `beet_core`, and a `Paint` in `beet_ui`'s style values.

## Primitives

- **Svg values.** An `SvgValue` is an attribute as svg writes it, ie path data, a transform, a length or a paint (`ui`), read once so that what lies between two of them is arithmetic. Markup has no types, so that is decided by what both read as, the table on `SvgValue`.
- **Path data.** `PathData` is a path's commands each made absolute, so two drawn with the same commands morph coordinate by coordinate, and `PathData::points` every point it names, whose bounds hold it.

## Timelines

- **Segments and tracks.** A `Segment` is one eased change, from one value to another over a span of time, and a `Track` every change to one address, in the order they start. The value at any time is the track's base before its first segment and the newest segment begun otherwise, held at its end once it is over, so a segment starting while another runs takes over from it. A value is anything bevy can interpolate (`TryStableInterpolate`).
- **Timelines.** A `Timeline` is each timestamp at which something began and the `TimelineEdit`s beginning then, a change of one value or a play, an entity sounding for a while. Its base holds each changed value as it was before any edit, so it seeks backward as well as forward, and a change with no base is refused. It may outlast its last edit, where a run ended on a wait.
- **Values.** A `TimelineValue` is a beet `Value` in its type's own serde form, so reading a timeline needs no type registry, or an angle about Z in degrees, since no change between two rotations passes a full turn.
- **Sampling.** `TimelineSampler` (`serde`) reads each change as what it changes, found from its address, a component's field by its type (`leaf/org.beet.vnd.bevytransform#transform.scale`) and an attribute by the table on `SvgValue` (`leaf/@fill`), after which a sample is arithmetic. A value it cannot read, and a change with nothing between its ends, ie pixels to percent, is an error as the sampler is made, every one named with its address, never one at a frame.
- **Interpolation** is found by `ReflectInterpolate`, declared `#[reflect(Interpolate)]` on a type or registered for a foreign one, as `VectorPlugin` does for bevy's numbers, vectors, rotations and colors. A type with none steps, its value the change's end from its start.
- **Stored** (`serde`), a `Timeline` of `SceneAddress` goes through any format beet reads, each address its `AddressRoot::Compiled` text and each time unit suffixed, ie `1.2s`.

## Shapes

Shapes are the `ui` feature, a picture living in geometry, transforms and a hierarchy rather than a document's flow.

- **Typed shapes.** `ShapeView` is one whole picture, an `<svg>` showing `size` of its plane, an ordinary layout box sized as a div is. `GroupShape`, `RectShape { half_size, round }`, `CircleShape { radius }`, `EllipseShape { half_size }`, `LineShape { vertices }`, `PolylineShape { vertices }`, `PolygonShape { vertices, round }`, `PathShape { data }` and `TextShape { text }` are the shapes within it, each a component authored under its own tag (`<CircleShape radius=2/>`) and lowered to the svg element it is most like. A `PolygonShape` whose `round` is above zero cuts each corner with a quadratic curve, never past half an edge, and is a `<path>`. Raw svg mixes with them either way.
- **The origin is the pivot.** A shape is geometry about its own origin, converting to its `bevy::shape` primitive so `Bounded2d` answers its bounds, and it scales and turns about that origin, so a part growing from its tip is authored with its tip at the origin and placed by translation. A view centers on its origin, as a bevy 2D camera does, unless `min` puts its corner elsewhere.
- **Transforms.** A shape's `Transform` is written after its placement, as css's `transform` applies after layout: `translate(placed + translation)`, then `rotate(angle) scale(scale)` where the turn is about Z, else the `matrix` of its projection, the top left 2×2 of the rotation times the scale with no perspective, so a turn about Y squashes a shape to a line at a quarter turn and mirrors it past one. Z translation and Z scale are ignored.
- **Coordinates** are svg's, y down, a positive rotation clockwise, painted in document order.
- **Styled as a div is.** A shape's looks are the style system's: `fill`, `stroke` and the rest are declared beside every other property, so rules, classes, `$token:` bindings and color schemes reach a shape as they reach a div, a picture's own names, ie `$token:LogoOld`, being `<StyleToken>` aliases of the theme's tones (`beet_ui`'s style module docs, Design tokens), and `Fill`, `Stroke` and `Opacity` are typed inline styles declaring theirs in the element's `InlineStyle`. A shape declaring no fill is black and one declaring no stroke has none, as in svg. Text reads its size, font and anchor from the cascade, and a `ShapeView` resets the page's pixel spacing and never lets the engine choose an optical size, a length in it being a unit of its plane. A shape is an element, its tag taking `class` and `id` as a div does (`ElementAttributes`), `<PolygonShape class="logo-part">`.
- **Placed as an absolute box is** (`ShapePlacement`). Every shape is out of flow, placed against its nearest view by the insets `top`, `right`, `bottom` and `left`, a `Px` one view unit and a `Percent` of the view, and by `justify-self` and `align-self`. A placement translates the shape's untransformed bounds, so a tweened scale or spin never moves it, and a group moves as one by the union of its children's bounds. It is resolved through the cascade as the shape is written, into its `transform`, so both targets draw the same, and on the terminal, whose cascade is live, a placement under a state follows it.
- **The component is the truth.** A shape requires its `Element` and its `ShapeWriter`, and every attribute it writes is an entity marked `Derived`, rewritten only where its value changes, as the shape, its `Transform` or what places it changes. `ShapeBounds` holds where it was last placed, for a group's bounds and an editor's selection. Its sync runs in `ShapeSyncSet`, ordered before the terminal rasterizes an svg and the live DOM patches.

A downstream shape implements `SvgShape`, requires its element and `ShapeWriter::of::<Self>()`, hooks `ShapeWriter::on_change` on insert, and installs by type with `SvgShape::install_shape`.

## Stills

A still is one instant of something moving as an image, and a storyboard one sheet of a timeline's stills, each labeled with its time (the glossary's Still). Both are the `raster` feature, how a timeline is seen without a browser, by a person or a test.

- **Applying an instant.** `TimelineSampler::apply` writes every address's value at a time into a world, each resolved through the document's keys (`SceneAddress::resolve`): an attribute set, added where absent and removed where the timeline has it absent, a field applied by reflection. Every address it cannot write is named in one error. A place entering an instance is refused, its scene keying its own entities.
- **Drawing it.** `StillRenderer` draws one outermost `<svg>`, ie a `ShapeView`, at any instant: the sample applied, the tree synced, the picture written as a rasterizer reads it (`beet_ui`'s `SvgRasterMarkup`, its tones resolved from its scope in the renderer's `ColorScheme`) and drawn by `SvgRasterizer` to a `Raster` at a `RasterFrame`. With no timeline every still is the picture as it is. A still holds only the fonts it is given, none by default, so it is the same on every machine, and text with no font is refused rather than drawn blank.
- **A storyboard.** `Storyboard` lays stills in a grid of `columns`, each labeled with its time in seconds, its times given, every so often or `Timeline::boundaries`, the instants an edit starts or ends.
- **Tested by pixel.** A `Raster` is a file snapshot (`xpect_file_snapshot_as`) compared pixel for pixel, and `xpect_agrees_with` checks two drawings agree by the `unexplained` and `smeared` metrics (`Agreement`), so a still is checked against a browser's screenshot.
- **From the CLI.** `beet still` and `beet storyboard` draw a package's document (`beet-cli`'s README).

## What it never holds

A world, outside the shapes and stills. Everything else here is a value and everything done with one is arithmetic, so nothing else names an entity.

## Features

With none the crate is `no_std` and needs only `beet_core`. `serde` adds a timeline's stored form and its sampler, the bridge from a stored value to a reflected type being serde's, `ui` the shapes and paints between two attribute values, on `beet_ui`'s style, and `raster` (`std`) stills and storyboards, on `beet_ui`'s `raster`. The umbrella crate's `vector` feature implies `ui`, and its `vector_raster` adds `raster`.
