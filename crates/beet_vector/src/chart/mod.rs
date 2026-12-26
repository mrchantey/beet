//! Charts: a series of numbers drawn as a line, bars or steps, on every
//! surface a document has.
//!
//! ```html
//! <Chart title="Beets picked" unit="kilograms">
//! 	<table>
//! 		<tr><th>Year</th><th>North bed</th><th>South bed</th></tr>
//! 		<tr><td>2021</td><td>120</td><td>80</td></tr>
//! 		<tr><td>2022</td><td></td><td>84</td></tr>
//! 		<tr><td>2023</td><td {ChartDetail{basis:Estimated, source:"The picker's diary"}}>131</td><td>90</td></tr>
//! 	</table>
//! </Chart>
//! ```
//!
//! ## Where the figures come from
//!
//! - A table: the first in the chart, or the one its `table` names by `id`
//!   anywhere in the document. Its first column is each row's period or
//!   category and each column after it a series, read as a formula reads a
//!   cell ([`CellValues`]). A second row of headers above, its cells spanning
//!   columns, names the group each series is in.
//! - Entities: a [`ChartSeries`] holding a [`ChartPoint`] for each figure,
//!   within a [`ChartGroup`] where series are grouped.
//!
//! Either is read into one [`ChartData`], and every form of the chart is
//! drawn from it, so no two can show different figures.
//!
//! ## How it is drawn
//!
//! ```mermaid
//! flowchart TD
//!     figures[a table or entities] --> data[ChartData]
//!     data --> parts[one svg of shapes, a ChartMark on each figure's]
//!     data --> words[the figures in words, and a table where there is none]
//!     parts --> page[a page and a picture show the svg]
//!     parts -->|each part's own color| cells[a terminal shows its CellDrawing]
//!     data --> cells
//! ```
//!
//! - Every part of the picture is a shape of its own, [`Derived`] and found
//!   again by its key ([`ChartPart`]), written only where it differs: a
//!   figure edited moves its own mark and the line through it. A rule on
//!   `.chart-mark`, or on a mark's element, restyles it on a page and in a
//!   terminal alike.
//! - A figure's mark carries what it shows ([`ChartMark`]) and the cell or
//!   point it was read from ([`ChartMarkOf`]).
//!
//! ## What it says of the figures
//!
//! - **A gap is a break, never a zero.** A blank cell holds no figure, and
//!   neither does a period no row names between periods that otherwise run
//!   regularly: the usual step is the commonest between them, the smallest
//!   of a tie. Days are never assumed regular, so there only a blank breaks
//!   a line.
//! - **A level is a point on its date, a total covers its period.** A
//!   [`ChartKind::Line`] joins levels, a [`ChartKind::Bar`] or
//!   [`ChartKind::Step`] covers each period from its start to its end, and
//!   nothing joins the one to the other.
//! - **Totals start from zero.** Levels do too, unless the least of them is
//!   past half the most.
//! - **A figure far past the rest is drawn at the edge**, an arrow and its
//!   value in words, so the rest stay readable ([`ValueScale`]).
//! - **What a figure rests on is a shape and a word**: measured is a square,
//!   reported a diamond, estimated a hollow circle, and one that does not say
//!   a plain circle ([`ChartBasis`]).
//!
//! ## Read without seeing it
//!
//! The author's table stays where they put it, and a chart of entities gets
//! one, folded beneath it. What a figure rests on and its source, a link
//! where it has one, are listed beneath in words, and the picture is one
//! image to a screen reader, named by what it shows.
mod chart_cells;
mod chart_data;
mod chart_draw;
mod chart_picture;
mod chart_plugin;
mod chart_reader;
mod chart_slots;
mod chart_style;
mod chart_types;
mod chart_words;
mod value_scale;
pub(crate) use chart_cells::*;
pub use chart_data::*;
pub use chart_draw::*;
pub(crate) use chart_picture::*;
pub use chart_plugin::*;
pub(crate) use chart_reader::*;
pub use chart_slots::*;
pub use chart_style::*;
pub use chart_types::*;
pub use chart_words::*;
pub use value_scale::*;
