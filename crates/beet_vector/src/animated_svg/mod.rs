//! Animated svg: a picture carrying its timeline as its own animation, which
//! a browser plays with no runtime, written as SMIL or as css
//! ([`SvgAnimation`]).
//!
//! [`AnimatedSvg`] writes one, and [`AnimatedSvgRenderer`] answers a tree's
//! picture as `image/svg+xml` with it, its form the `svg-animation` param.
//!
//! ## The picture
//!
//! - **As a rasterizer reads it.** Every element is written with its looks
//!   from the cascade as presentation attributes, every paint plain hex in
//!   its scheme, so the file is the same in a page, an `<img>` and a
//!   rasterizer. A page's class is never written, since a page's sheet must
//!   not style a picture again.
//! - **Every element the timeline shows.** The picture is read at its start
//!   and at each instant an entity is inserted, moved or removed. An
//!   element inserted part way is in the file from the start, hidden until
//!   its time, one removed is shown until its time, and one moved is two,
//!   one under each parent, each shown for its time. A text that changes is
//!   one element per text, each shown for its time, since neither form can
//!   change text.
//! - **A still end.** Reduced motion, a terminal and anything that cannot
//!   animate, ie `resvg`, show the finished picture. SMIL writes a still
//!   copy of its end, with no ids of its own, which only
//!   `prefers-reduced-motion:no-preference` hides, showing the group that
//!   moves. Css writes one tree, its plain attributes the end, and applies
//!   its animations only under `prefers-reduced-motion:no-preference`.
//!
//! ## The changes
//!
//! Each set and ease of the timeline that changes what the picture writes is
//! one animation of its own, beginning at its time with its start written,
//! so of two changing one thing the newest begun wins and holds its end, as
//! the timeline's takeover rule says, and an overlap is never cut.
//!
//! - **What it changes** is read as written. A shape's `Transform` is
//!   arithmetic, a level at a time. Anything else, an attribute, a typed
//!   style such as `Fill.paint`, or a shape's geometry such as
//!   `CircleShape.radius`, is read by showing the picture as the change
//!   begins and writing the changed value at each knot of its ease, so each
//!   attribute it moves, ie `fill` or `r`, is eased through the values
//!   written there.
//! - **Numbers.** Times are whole milliseconds, which is all Firefox keeps,
//!   spline controls have four digits, and key times four or as many more as
//!   place them within a tenth of a millisecond.
//!
//! ## SMIL
//!
//! - **An ease** is its bezier pieces with every control within zero to one
//!   (`EaseFit::unit`), a straight one no spline at all, and one that jumps
//!   (`EaseFunction::Steps`) a discrete animation. A set, and an ease of a
//!   value with nothing between its ends, is a `<set>` at its time. A jump
//!   as a change ends is keyed half a millisecond early, since Chromium
//!   samples a discrete animation's last interval at its end.
//! - **A shape's transform** is a `<g>` for each level that changes,
//!   translate outside rotate outside scale, since SMIL multiplies
//!   transforms in the order they begin, the innermost on the shape itself
//!   where nothing still lies within it. A turn about Z is an angle eased as
//!   its part is, so `Transform.rotation:z` by 360 passes a full turn, and
//!   an ease of the whole rotation between two turns about Z turns the
//!   shortest way. A turn off Z is read densely, near every frame, as a
//!   turn, a skew and a scale, since SMIL has no matrix to ease.
//! - **Refused.** An ease between two theme tones, which Chromium paints
//!   black, naming the css form, a change removing an attribute, and a raw
//!   `transform` changing between functions, each named with its address and
//!   time.
//!
//! ## Css
//!
//! - **Its sheet** is one `<style>`: the looks every reader of `@media`
//!   applies, then each element's `animation` list under
//!   `prefers-reduced-motion:no-preference`, then the keyframes, one per
//!   distinct body. An element lists its animations in the order they
//!   begin, since of two moving one property the later listed wins.
//! - **Safe inline.** Every class and keyframes name begins with a digest
//!   of the file, and nothing is selected by id or bare element, so two
//!   different files on one page keep to their own rules.
//! - **Before a change begins** its property shows the value first shown:
//!   the first animation of each property fills backward with its start
//!   where that is it, else a hold of it runs until the first begins, as for
//!   an ease jumping as it begins, an absent attribute holding its
//!   property's `initial` value.
//! - **An ease** is its bezier pieces with controls free past zero and one
//!   (`EaseFit::free`), a keyframe at each knot timed by its piece's
//!   `cubic-bezier`, so `BackOut` is one curve, and one that jumps a
//!   `steps()` whole.
//! - **A shape's transform** is css's `translate`, `rotate` and `scale`, in
//!   `px` and `deg` about its origin (`transform-origin:0 0`), each animated
//!   on the shape itself, so a turn about Z passes a full turn as SMIL's
//!   does. A turn off Z is read densely as one `transform` of a turn, a skew
//!   and a scale on the shape, within a `<g>` translating it, since Chromium
//!   drops an element's own `translate` while a `transform` animation fills
//!   backward.
//! - **Themed.** A paint following a palette tone is that tone's variable,
//!   its hex the fallback, so a themed page's picture follows a theme change
//!   mid animation.
//! - **Shown for a span.** An element shown for part of the timeline is
//!   hidden by `visibility` keyframes, since one hidden by `display:none`
//!   and shown again restarts its animations, and a picture hidden so, ie
//!   one of a pair swapped by color scheme, starts over when shown.
//! - **Refused.** A change css has no property for, ie a `viewBox`, naming
//!   the SMIL form. A moving `<polygon>` or `<polyline>` is written as the
//!   `<path>` that draws it, since css moves a path's `d` alone.
mod animated_svg;
mod animated_svg_renderer;
mod change;
mod css;
mod picture_tree;
mod smil;
mod svg_animation;
mod svg_node;
mod svg_number;
pub use animated_svg::*;
pub use animated_svg_renderer::*;
pub(crate) use change::*;
pub(crate) use css::*;
pub(crate) use picture_tree::*;
pub(crate) use smil::*;
pub use svg_animation::*;
pub(crate) use svg_node::*;
pub(crate) use svg_number::*;
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod chromium;
#[cfg(test)]
mod test;
