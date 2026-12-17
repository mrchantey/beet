//! Animated svg: a picture carrying its timeline as its own SMIL animation,
//! which a browser plays with no runtime.
//!
//! [`AnimatedSvg`] writes one, and [`AnimatedSvgRenderer`] answers a tree's
//! picture as `image/svg+xml` with it.
//!
//! ## The picture
//!
//! - **As a rasterizer reads it.** Every element is written with its looks
//!   from the cascade as presentation attributes and every paint plain hex
//!   in its scheme, so the file is the same in a page, an `<img>` and a
//!   rasterizer. A `class` is never written, since a page's sheet must not
//!   style a picture again.
//! - **Every element the timeline shows.** The picture is read at its start
//!   and at each instant an entity is inserted, moved or removed. An
//!   element inserted part way is in the file from the start, hidden until
//!   its time, one removed is shown until its time, and one moved is two,
//!   one under each parent, each shown for its time. A text that changes is
//!   one element per text, each shown for its time, since SMIL cannot change
//!   text.
//! - **A still end.** The file holds a still copy of its end, with no ids of
//!   its own, and only `prefers-reduced-motion:no-preference` hides it and
//!   shows the group that moves. So reduced motion, a terminal and anything
//!   that cannot animate, ie `resvg`, show the finished picture.
//!
//! ## The changes
//!
//! Each set and ease of the timeline that changes what the picture writes is
//! one animation element of its own, beginning at its time with its start
//! written, so of two changing one thing the newest begun wins and holds its
//! end, as the timeline's takeover rule says, and an overlap is never cut.
//!
//! - **What it changes** is read as written. A shape's `Transform` is
//!   arithmetic, a level at a time. Anything else, an attribute, a typed
//!   style such as `Fill.paint`, or a shape's geometry such as
//!   `CircleShape.radius`, is read by showing the picture as the change
//!   begins and writing the changed value at each knot of its ease, so each
//!   attribute it moves, ie `fill` or `r`, is eased through the values
//!   written there.
//! - **An ease** is its bezier pieces with every control within zero to one
//!   (`EaseFit::unit`), a straight one no spline at all, and one that jumps
//!   (`EaseFunction::Steps`) a discrete animation. A set, and an ease of a
//!   value with nothing between its ends, is a `<set>` at its time.
//! - **A shape's transform** is a `<g>` for each level that changes,
//!   translate outside rotate outside scale, since SMIL multiplies
//!   transforms in the order they begin, the innermost on the shape itself
//!   where nothing still lies within it. A turn about Z is an angle eased as
//!   its part is, so `Transform.rotation:z` by 360 passes a full turn, and
//!   an ease of the whole rotation between two turns about Z turns the
//!   shortest way. A turn off Z is read densely, near every frame, as a
//!   turn, a skew and a scale, since SMIL has no matrix to ease.
//! - **Numbers.** Times are whole milliseconds, which is all Firefox keeps,
//!   written as seconds, spline controls have four digits, and key times
//!   four or as many more as place them within a tenth of a millisecond. A
//!   jump as a change ends is keyed half a millisecond early, since
//!   Chromium samples a discrete animation's last interval at its end.
//! - **Refused.** An ease between two theme tones, which Chromium paints
//!   black, a change removing an attribute, and a raw `transform` changing
//!   between functions, each named with its address and time.
mod animated_svg;
mod animated_svg_renderer;
mod change;
mod picture_tree;
mod smil;
mod svg_node;
pub use animated_svg::*;
pub use animated_svg_renderer::*;
pub(crate) use change::*;
pub(crate) use picture_tree::*;
pub(crate) use smil::*;
pub(crate) use svg_node::*;
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod chromium;
#[cfg(test)]
mod test;
