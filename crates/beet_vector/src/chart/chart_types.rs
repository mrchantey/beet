//! What an author writes: a [`Chart`], and where its figures are entities
//! the [`ChartGroup`], [`ChartSeries`] and [`ChartPoint`] holding them.
use crate::prelude::*;

/// A series of numbers drawn as a chart, a `<figure>` around the table or the
/// entities holding them, see the [module](super) docs.
///
/// ```html
/// <Chart title="Beets picked" unit="kilograms" table="harvest"/>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("figure"))]
#[component(
	on_insert = Classes::mark(|_: &Chart| [CHART]),
	on_discard = Classes::unmark(|_: &Chart| [CHART])
)]
pub struct Chart {
	/// What it shows, written above it.
	pub title: SmolStr,
	/// What its figures count, ie `kilograms`, `%` or `$`.
	pub unit: SmolStr,
	/// How each series is drawn; unset, a line over periods and bars across
	/// categories.
	pub kind: Option<ChartKind>,
	/// The `id` of the table it draws; unset, the first within it.
	pub table: Option<SmolStr>,
	/// Whether each series has a panel of its own, all on one scale.
	pub split: bool,
	/// The least its scale shows, chosen for its figures where unset.
	pub min: Option<f64>,
	/// The most its scale shows, chosen for its figures where unset.
	pub max: Option<f64>,
}

impl ElementAttributes for Chart {}

/// How a series is drawn, which says what its figures are.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Default)]
pub enum ChartKind {
	/// Levels, each a point on its date, joined in turn.
	#[default]
	Line,
	/// Totals, each a bar covering its period or beside its category.
	Bar,
	/// Totals, each a tread covering its period.
	Step,
}

impl ChartKind {
	/// Whether its figures are totals over a period rather than levels on a
	/// date.
	pub fn is_total(self) -> bool { !matches!(self, Self::Line) }

	/// Its name in a sentence, ie `bar`.
	pub fn name(self) -> &'static str {
		match self {
			Self::Line => "line",
			Self::Bar => "bar",
			Self::Step => "step",
		}
	}
}

/// Series of a [`Chart`] drawn in a panel of their own, ie one bed of a
/// garden, every group's on one scale.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChartGroup {
	/// What the group is, written above its panel.
	pub name: SmolStr,
}

/// A series of a [`Chart`], its figures the [`ChartPoint`]s beneath it.
///
/// ```html
/// <ChartSeries name="North bed" kind=Bar>
/// 	<ChartPoint period="2021" value=120/>
/// 	<ChartPoint period="2022"/>
/// </ChartSeries>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChartSeries {
	/// What the series is.
	pub name: SmolStr,
	/// How it is drawn; unset, as its [`Chart`] is.
	pub kind: Option<ChartKind>,
}

/// One figure of a [`ChartSeries`].
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChartPoint {
	/// The period or the category it is of, ie `2021`, `2021-03`,
	/// `2021-07/2022-06` or `Golden`.
	pub period: SmolStr,
	/// The figure, `None` where there is none, which is seen as missing.
	pub value: Option<f64>,
}

/// What a figure rests on, spread on the cell or the [`ChartPoint`] holding
/// it.
///
/// ```html
/// <td {ChartDetail{basis:Reported, source:"Almanac", link:"/almanac"}}>120</td>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ChartDetail {
	/// How the figure is known, `None` where nothing says.
	pub basis: Option<ChartBasis>,
	/// Where it comes from, in words.
	pub source: SmolStr,
	/// Where its source is read, its words the link's.
	pub link: SmolStr,
}

impl ChartDetail {
	/// Whether it says nothing.
	pub fn is_empty(&self) -> bool { *self == Self::default() }

	/// What its source is called: its words, else its link.
	pub fn source_name(&self) -> &SmolStr {
		match self.source.is_empty() {
			true => &self.link,
			false => &self.source,
		}
	}
}

/// How a figure is known, each told apart by a shape and a word as well as
/// where it sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
pub enum ChartBasis {
	/// Counted or measured, a square.
	Measured,
	/// Said by somebody, a diamond.
	Reported,
	/// Worked out or guessed, a hollow circle.
	Estimated,
}

impl ChartBasis {
	/// Every basis, in the order a legend lists them.
	pub const ALL: [Self; 3] =
		[Self::Measured, Self::Reported, Self::Estimated];

	/// Its word in a sentence, ie `estimated`.
	pub fn name(self) -> &'static str {
		match self {
			Self::Measured => "measured",
			Self::Reported => "reported",
			Self::Estimated => "estimated",
		}
	}

	/// The glyph a terminal marks a figure of `basis` with, one nothing is
	/// said of a plain circle.
	pub fn glyph(basis: Option<Self>) -> &'static str {
		match basis {
			None => "●",
			Some(Self::Measured) => "■",
			Some(Self::Reported) => "◆",
			Some(Self::Estimated) => "○",
		}
	}
}
