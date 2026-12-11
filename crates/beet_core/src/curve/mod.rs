//! Curves and the math of motion over them (the `bevy_curve` feature): a
//! [`Fraction`] of a whole, and an ease as cubic bezier pieces
//! ([`EaseSpline`]), what a format animating by keyframes carries.
//!
//! - **Fractions.** A [`Fraction`] is a share of a whole, zero for none of it
//!   and one for all, ie how far through a segment a time is. It is never
//!   clamped by its type, since an eased fraction overshoots on purpose, ie
//!   `BackOut`.
//! - **Ease splines.** An [`EaseSpline`] is an ease as cubic bezier pieces,
//!   each between two [`EaseKnot`], a knot per key time and a bezier per
//!   interval. [`EaseSpline::of_ease`] fits one to a bevy `EaseFunction` and
//!   [`EaseSpline::fit`] to any `Curve<f32>` over the unit interval, with the
//!   fewest pieces it finds within the tolerance an [`EaseFit`] names.
//!   [`EasePiece::of_ease`] answers only where one piece says all of it.
//! - **Controls.** A piece's two controls are shares of its time and of its
//!   rise, the four numbers of a `cubic-bezier`. A polynomial of degree three
//!   or less is exact with its control times at a third and two thirds,
//!   `QuadraticIn` the bezier `(1/3, 0, 2/3, 1/3)`, and one made of several
//!   is exact with a piece each, ie `CubicInOut` in two. Anything else has
//!   its times searched for, so `CircularIn` with its vertical end is one
//!   piece.
//! - **Control bounds.** [`ControlBounds::Unit`] keeps every control value
//!   between a piece's two knots, what SMIL's `keySplines` takes, so an ease
//!   that turns around is cut at each turn. [`ControlBounds::Free`] lets a
//!   piece overshoot, what css's `cubic-bezier` takes, so `BackIn` is one
//!   piece. [`ControlBounds::Straight`] makes every piece a line, what css's
//!   `linear()` takes.
mod ease_fit;
mod ease_spline;
mod fraction;
pub use ease_fit::*;
pub use ease_spline::*;
pub use fraction::*;
