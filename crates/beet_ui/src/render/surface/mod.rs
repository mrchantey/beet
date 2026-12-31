//! What a surface's one layout engine reads of the surface it lays out on.
//!
//! A surface is any root a tree is laid out and painted on, a terminal's
//! character cells or a display's pixels, and carries [`SurfaceMetrics`]:
//! how a css length becomes its layout units, how thick a border is, how
//! tall a row, and [`TextMeasure`], how its text measures. Measure and
//! layout read nothing else of it, so the cell grid is one case of the
//! engine, [`SurfaceMetrics::CHARCELL`], and a pixel surface another,
//! [`SurfaceMetrics::pixel`]. Each frame its buffer writes its extent into
//! [`SurfaceSize`], and the walk is handed a [`SurfaceContext`] holding all
//! three.
mod surface_metrics;
pub use surface_metrics::*;
mod text_measure;
pub use text_measure::*;
mod surface_contexts;
pub use surface_contexts::*;
