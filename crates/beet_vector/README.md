# beet_vector

Primitives, eases, timelines and renderers for vector math. A paint, a path or a transform is a value, an ease is how one becomes another, and a timeline is every such change, whose every instant can be computed without running anything.

## Primitives

- **Paint.** A `Paint` is nothing, a color, a css variable or a mix of two, its stored form its css text. Colors mix in sRGB as css and SMIL do, and between two variables is a `color-mix`, which follows a theme.
- **Svg values.** An `SvgValue` is an attribute as svg writes it, ie path data, a transform or a length, read once so that what lies between two of them is arithmetic. Markup has no types, so that is decided by what both read as, the table on `SvgValue`.

## Eases

- **Fractions.** A `Fraction` is a share of a whole, zero for none of it and one for all, ie how far through a segment a time is. It is never clamped by its type, since an eased fraction overshoots on purpose, ie `BackOut`.
- **Ease splines.** An `EaseSpline` is an ease as cubic bezier pieces, each between two `EaseKnot`, what a format animating by keyframes can carry: a knot per key time and a bezier per interval. `EaseSpline::of_ease` fits one to a bevy `EaseFunction` and `EaseSpline::fit` to any `Curve<f32>` over the unit interval, with the fewest pieces it finds within the tolerance an `EaseFit` names. `EasePiece::of_ease` answers only where one piece says all of it.
- **Controls.** A piece's two controls are shares of its time and of its rise, the four numbers of a `cubic-bezier`. A polynomial of degree three or less is exact with its control times at a third and two thirds, `QuadraticIn` the bezier `(1/3, 0, 2/3, 1/3)`, and one made of several is exact with a piece each, ie `CubicInOut` in two. Anything else has its times searched for, so `CircularIn` with its vertical end is one piece.
- **Control bounds.** `ControlBounds::Unit` keeps every control value between a piece's two knots, what SMIL's `keySplines` takes, so an ease that turns around is cut at each turn. `Free` lets a piece overshoot, what css's `cubic-bezier` takes, so `BackIn` is one piece. `Straight` makes every piece a line, what css's `linear()` takes.

## Timelines

- **Segments and tracks.** A `Segment` is one eased change, from one value to another over a span of time, and a `Track` every change to one address, in the order they start. The value at any time is the track's base before its first segment and the newest segment begun otherwise, held at its end once it is over, so a segment starting while another runs takes over from it. A value is anything bevy can interpolate (`TryStableInterpolate`).
- **Timelines.** A `Timeline` is each timestamp at which something began and the `TimelineEdit`s beginning then, a change of one value or a play, an entity sounding for a while. Its base holds each changed value as it was before any edit, so it seeks backward as well as forward, and a change with no base is refused. It may outlast its last edit, where a run ended on a wait.
- **Values.** A `TimelineValue` is a beet `Value` in its type's own serde form, so reading a timeline needs no type registry, or an angle about Z in degrees, since no change between two rotations passes a full turn.
- **Sampling.** `TimelineSampler` (`serde`) reads each change as what it changes, found from its address, a component's field by its type (`leaf/org.beet.vnd.bevytransform#transform.scale`) and an attribute by the table on `SvgValue` (`leaf/@fill`), after which a sample is arithmetic. A value it cannot read, and a change with nothing between its ends, ie pixels to percent, is an error as the sampler is made, every one named with its address, never one at a frame.
- **Interpolation** is found by `ReflectInterpolate`, declared `#[reflect(Interpolate)]` on a type or registered for a foreign one, as `VectorPlugin` does for bevy's numbers, vectors, rotations and colors. A type with none steps, its value the change's end from its start.
- **Stored** (`serde`), a `Timeline` of `SceneAddress` goes through any format beet reads, each address its `AddressRoot::Compiled` text and each time unit suffixed, ie `1.2s`.

## Shapes

- **Typed shapes.** `ShapeView` is an `<svg>` showing the part of its plane from `min`, `size` across, and `GroupShape`, `RectShape`, `CircleShape`, `EllipseShape`, `LineShape`, `PolylineShape`, `PolygonShape`, `PathShape` and `TextShape` are the shapes within it, each a component authored under its own tag and lowered to the svg element it is most like. A `PolygonShape` whose `round` is above zero cuts each corner with a quadratic curve, never past half an edge, and is a `<path>`. Raw svg mixes with them either way, a `<rect>` in a `ShapeView` or a `CircleShape` in an `<svg>`.
- **Shared.** Spread beside any shape, bevy's `Transform`, `Pivot`, `Fill`, `Stroke` and `Opacity`. A shape with no `Fill` is black and one with no `Stroke` has none, as in svg. A `Transform` is drawn `translate(translation + pivot) rotate(angle) scale(scale) translate(-pivot)`, Z translation and Z scale ignored, and a rotation off the Z axis is an error naming the entity.
- **Coordinates** are svg's, y down, a positive rotation clockwise, painted in document order.
- **The component is the truth.** A shape requires its `Element` and its `ShapeWriter`, and every attribute it writes is an entity marked `Derived`, rewritten only where its value changes, as the shape or a shared component is inserted, changed or removed. A paint is written in `style`, since a variable is no presentation attribute's value, and text always declares `font-optical-sizing:none`.
- **Text forms.** `Paint` and `PathData` are authored as the text css and svg write them, through their `LiteralParser` entries, so `{Fill{paint: "var(--leaf)"}}` and `<PathShape data="M0 0L1 1Z"/>` build. `Paint::resolve_text` writes every variable and mix in a text as hex, for a raster that reads no css.

A downstream shape implements `SvgShape`, requires its element and `ShapeWriter::of::<Self>()`, hooks `ShapeWriter::on_change` on insert, and installs by type with `SvgShape::install_shape`.

## What it never holds

A world, outside the shapes. Everything else here is a value and everything done with one is arithmetic, so nothing else names an entity.

## Features

With none the crate is `no_std` and needs only `beet_core`, shapes included. `serde` adds a timeline's stored form and its sampler, the bridge from a stored value to a reflected type being serde's.
