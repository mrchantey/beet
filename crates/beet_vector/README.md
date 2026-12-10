# beet_vector

Curves and timelines, a value changing over time, sampled at any instant or written out as the fewest bezier pieces that say the same thing.

## What it holds

- **Fractions.** A `Fraction` is a share of a whole, zero for none of it and one for all, ie how far through a segment a time is. It is never clamped by its type, since an eased fraction overshoots on purpose, ie `BackOut`.
- **Ease splines.** An `EaseSpline` is an ease as cubic bezier pieces, each between two `EaseKnot`, what a format animating by keyframes can carry: a knot per key time and a bezier per interval. `EaseSpline::of_ease` fits one to a bevy `EaseFunction` and `EaseSpline::fit` to any `Curve<f32>` over the unit interval, within the tolerance an `EaseFit` names. Every piece runs time evenly, its control times fixed at a third and two thirds, so a piece is two numbers and a polynomial ease of degree three or less is one exact piece: `QuadraticIn` is the bezier `(1/3, 0, 2/3, 1/3)`. An ease made of several polynomials is exact with a piece each, ie `CubicInOut` in two and `BounceOut` in seven, and anything else is split until it is within the tolerance.
- **Control bounds.** `ControlBounds::Unit` keeps every control value between a piece's two knots, what SMIL's `keySplines` takes, so an ease that turns around is cut at each turn and a piece never overshoots. `ControlBounds::Free` lets a piece overshoot, what css's `cubic-bezier` takes, so `BackIn` is one piece.
- **Segments and tracks.** A `Segment` is one eased change of a value, from one value to another over a span of time, and a `Track` the segments changing one value, in the order they start. `Track::sample` answers the value at any time: the track's base before its first segment, the newest segment begun otherwise, held at its end once it is over, so a segment starting while another runs takes over from it. A value is anything bevy can interpolate (`TryStableInterpolate`), so a track of `Vec3`, of `Quat` or of a color samples the same way.

## What it never holds

No world and no renderer: a track is a value and sampling it is arithmetic. Nothing here names a scene, an entity or a file format.

## Building

Rust alone. With no features the crate is `no_std`, needing only `beet_core`.
