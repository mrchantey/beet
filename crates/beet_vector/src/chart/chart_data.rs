//! [`ChartData`], what every form of a chart is drawn from.
use crate::prelude::*;

/// The figures of a [`Chart`] read from its table or its entities, the one
/// thing its picture, its cells and its words are drawn from. Derived, so
/// never saved.
#[derive(Debug, Default, Clone, PartialEq, Component)]
pub struct ChartData {
	/// The chart's [title](Chart::title).
	pub title: SmolStr,
	/// The chart's [unit](Chart::unit).
	pub unit: SmolStr,
	/// Whether each series has a panel of its own.
	pub split: bool,
	/// The least its scale shows, where the author says.
	pub min: Option<f64>,
	/// The most its scale shows, where the author says.
	pub max: Option<f64>,
	/// Whether its figures are entities, with no table an author wrote.
	pub needs_table: bool,
	/// The periods or categories its figures are of.
	pub slots: ChartSlots,
	/// Its series, in the order written.
	pub series: Vec<ChartDataSeries>,
}

/// One series of a [`ChartData`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChartDataSeries {
	/// What the series is.
	pub name: SmolStr,
	/// The [group](ChartGroup) it is in, empty for none.
	pub group: SmolStr,
	/// How it is drawn.
	pub kind: ChartKind,
	/// Its figure in each of the [slots](ChartData::slots), in their order.
	pub figures: Vec<ChartFigure>,
}

/// What a series holds in one slot.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChartFigure {
	/// The figure, `None` where there is none.
	pub value: Option<f64>,
	/// What it rests on.
	pub detail: ChartDetail,
	/// The cell or [`ChartPoint`] it was read from.
	pub datum: Option<Entity>,
}

impl ChartDataSeries {
	/// What it is called on its own, its group before its name.
	pub fn full_name(&self) -> SmolStr {
		match (self.group.is_empty(), self.name.is_empty()) {
			(true, _) => self.name.clone(),
			(false, true) => self.group.clone(),
			(false, false) => format!("{}, {}", self.group, self.name).into(),
		}
	}

	/// Whether a line through it breaks at `slot`: it holds no figure there.
	pub fn is_missing(&self, slot: usize) -> bool {
		self.figures
			.get(slot)
			.is_none_or(|figure| figure.value.is_none())
	}

	/// Its runs of slots that hold a figure, a line drawn through each.
	pub fn runs(&self) -> Vec<Vec<(usize, f64)>> {
		self.figures
			.iter()
			.enumerate()
			.map(|(slot, figure)| Some((slot, figure.value?)))
			.collect::<Vec<_>>()
			.split(|figure| figure.is_none())
			.map(|run| run.iter().flatten().copied().collect::<Vec<_>>())
			.filter(|run| !run.is_empty())
			.collect()
	}
}

impl ChartData {
	/// The most series told apart by color in one panel; a panel of more is
	/// split, each series having its own.
	pub const COLORS: usize = 8;

	/// The scale every panel shares.
	pub fn scale(&self) -> ValueScale {
		let values = self
			.series
			.iter()
			.flat_map(|series| series.figures.iter())
			.filter_map(|figure| figure.value)
			.collect::<Vec<_>>();
		let is_total = self.series.iter().any(|series| series.kind.is_total());
		ValueScale::new(&values, is_total, self.min, self.max)
	}

	/// How its figures are written.
	pub fn unit(&self) -> ChartUnit<'_> { ChartUnit(&self.unit) }

	/// Whether it holds no figure at all.
	pub fn is_empty(&self) -> bool {
		self.series.iter().all(|series| series.runs().is_empty())
	}

	/// Whether it is bars across categories, which lie on their side with
	/// each category's name beside them.
	pub fn is_sideways(&self) -> bool {
		!self.slots.is_time()
			&& self
				.series
				.iter()
				.all(|series| series.kind == ChartKind::Bar)
	}

	/// The names of its series, each once, in the order written.
	pub fn names(&self) -> Vec<&SmolStr> {
		let mut names = Vec::new();
		for series in &self.series {
			if !names.contains(&&series.name) {
				names.push(&series.name);
			}
		}
		names
	}

	/// Which color the series called `name` is, the same in every panel, or
	/// the first for all where there are more names than colors.
	pub fn color(&self, name: &str) -> usize {
		let names = self.names();
		match names.len() > Self::COLORS {
			true => 0,
			false => names
				.iter()
				.position(|found| found.as_str() == name)
				.unwrap_or_default(),
		}
	}

	/// Its panels, each a heading and the series in it: one a group, one a
	/// series where split or where there are more than colors tell apart, else
	/// one.
	pub fn panels(&self) -> Vec<(SmolStr, Vec<usize>)> {
		let mut panels = Vec::<(SmolStr, Vec<usize>)>::new();
		for (index, series) in self.series.iter().enumerate() {
			match panels.iter_mut().find(|(group, _)| *group == series.group) {
				Some((_, members)) => members.push(index),
				None => panels.push((series.group.clone(), vec![index])),
			}
		}
		let crowded = self.names().len() > Self::COLORS;
		match self.split || crowded {
			false => panels,
			true => (0..self.series.len())
				.map(|index| (self.series[index].full_name(), vec![index]))
				.collect(),
		}
	}

	/// The names a legend tells apart by color, none where there is one or
	/// each has its own panel.
	pub fn legend(&self) -> Vec<&SmolStr> {
		let shares_panel =
			self.panels().iter().any(|(_, members)| members.len() > 1);
		match shares_panel {
			true => self.names(),
			false => Vec::new(),
		}
	}

	/// Each basis its figures rest on, in the order a legend lists them.
	pub fn bases(&self) -> Vec<ChartBasis> {
		ChartBasis::ALL
			.into_iter()
			.filter(|basis| {
				self.series
					.iter()
					.flat_map(|series| series.figures.iter())
					.any(|figure| {
						figure.value.is_some()
							&& figure.detail.basis == Some(*basis)
					})
			})
			.collect()
	}

	/// The slots `series` holds no figure in between two it holds one in,
	/// though its panel has some there, where its line breaks.
	pub fn breaks(&self, series: usize) -> Vec<usize> {
		let empty = self
			.panels()
			.iter()
			.find(|(_, members)| members.contains(&series))
			.map(|(_, members)| self.empty_slots(members))
			.unwrap_or_default();
		let series = &self.series[series];
		let held = (0..self.slots.len())
			.filter(|slot| !series.is_missing(*slot))
			.collect::<Vec<_>>();
		held.windows(2)
			.flat_map(|pair| pair[0] + 1..pair[1])
			.filter(|slot| !empty.contains(slot))
			.collect()
	}

	/// The slots every one of `members` lacks a figure in, though the chart
	/// has some.
	pub fn empty_slots(&self, members: &[usize]) -> Vec<usize> {
		if self.is_empty() {
			return Vec::new();
		}
		(0..self.slots.len())
			.filter(|slot| {
				members
					.iter()
					.all(|index| self.series[*index].is_missing(*slot))
			})
			.collect()
	}
}
