//! What a chart says in words: its description, each figure's and the notes
//! beneath it.
use crate::prelude::*;

/// Figures resting on the same thing, one line of the notes beneath a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartNote {
	/// What they rest on.
	pub detail: ChartDetail,
	/// Which they are, ie `North bed 2021, 2023`, or every one.
	pub figures: SmolStr,
}

impl ChartData {
	/// What the chart shows, as a screen reader names its picture: how it is
	/// drawn, of what, from when to when and what is missing.
	pub fn describe(&self) -> String {
		let mut kinds = Vec::new();
		for series in &self.series {
			if !kinds.contains(&series.kind) {
				kinds.push(series.kind);
			}
		}
		let kinds = kinds
			.into_iter()
			.map(ChartKind::name)
			.collect::<Vec<_>>()
			.join(" and ");
		let mut out = match kinds.is_empty() {
			true => "Chart".to_string(),
			false => {
				format!("{}{} chart", kinds[..1].to_uppercase(), &kinds[1..])
			}
		};
		if !self.title.is_empty() {
			out.push_str(&format!(": {}", self.title));
		}
		if !self.unit.is_empty() {
			out.push_str(&format!(", in {}", self.unit));
		}
		if self.is_empty() {
			out.push_str(". No data.");
			return out;
		}
		let names = self
			.series
			.iter()
			.map(ChartDataSeries::full_name)
			.filter(|name| !name.is_empty())
			.collect::<Vec<_>>();
		if !names.is_empty() {
			out.push_str(&format!(". {}", names.join("; ")));
		}
		if let ([first, .., last], true) =
			(self.slots.as_slice(), self.slots.is_time())
		{
			out.push_str(&format!(", {} to {}", first.label, last.label));
		}
		let missing = self
			.series
			.iter()
			.filter_map(|series| {
				let slots = (0..self.slots.len())
					.filter(|slot| series.is_missing(*slot))
					.collect::<Vec<_>>();
				(!slots.is_empty()).then(|| self.name_figures(series, &slots))
			})
			.collect::<Vec<_>>();
		if !missing.is_empty() {
			out.push_str(&format!(". No data for {}", missing.join("; ")));
		}
		out.push('.');
		out
	}

	/// One figure in words: its series, period, value, how it is known and
	/// where it comes from, ie `North bed, 2021: 120 kilograms, estimated,
	/// from the picker's diary`.
	pub fn describe_figure(&self, series: usize, slot: usize) -> String {
		let series = &self.series[series];
		let label = &self.slots[slot].label;
		let mut out = match self.name_beside_others(series) {
			name if name.is_empty() => label.to_string(),
			name => format!("{name}, {label}"),
		};
		let figure = &series.figures[slot];
		match figure.value {
			Some(value) => {
				out.push_str(&format!(": {}", self.unit().write(value)))
			}
			None => out.push_str(": no data"),
		}
		if let Some(basis) = figure.detail.basis {
			out.push_str(&format!(", {}", basis.name()));
		}
		let source = figure.detail.source_name();
		if !source.is_empty() {
			out.push_str(&format!(", from {source}"));
		}
		out
	}

	/// What its figures rest on, a note for each different thing said of
	/// any.
	pub fn notes(&self) -> Vec<ChartNote> {
		let mut details = Vec::<ChartDetail>::new();
		let mut all_say = true;
		for figure in self.series.iter().flat_map(|series| &series.figures) {
			all_say &= figure.value.is_none() || !figure.detail.is_empty();
			if !figure.detail.is_empty() && !details.contains(&figure.detail) {
				details.push(figure.detail.clone());
			}
		}
		let every = all_say && details.len() == 1;
		details
			.into_iter()
			.map(|detail| {
				let figures = self
					.series
					.iter()
					.filter_map(|series| {
						let slots = (0..self.slots.len())
							.filter(|slot| {
								series.figures[*slot].detail == detail
							})
							.collect::<Vec<_>>();
						(!slots.is_empty())
							.then(|| self.name_figures(series, &slots))
					})
					.collect::<Vec<_>>()
					.join("; ");
				ChartNote {
					detail,
					figures: match every {
						true => "every figure".into(),
						false => figures.into(),
					},
				}
			})
			.collect()
	}

	/// `slots` of `series` in words, a run of three or more by its ends, ie
	/// `North bed 2019, 2021 to 2024`.
	fn name_figures(
		&self,
		series: &ChartDataSeries,
		slots: &[usize],
	) -> String {
		let names = slots
			.chunk_by(|first, second| {
				self.slots.is_time() && first + 1 == *second
			})
			.flat_map(|run| match run {
				[first, _, .., last] => vec![format!(
					"{} to {}",
					self.slots[*first].label, self.slots[*last].label
				)],
				run => run
					.iter()
					.map(|slot| self.slots[*slot].label.to_string())
					.collect(),
			})
			.collect::<Vec<_>>()
			.join(", ");
		match self.name_beside_others(series) {
			name if name.is_empty() => names,
			name => format!("{name} {names}"),
		}
	}

	/// What `series` is called among the chart's, nothing where it is the
	/// only one.
	fn name_beside_others(&self, series: &ChartDataSeries) -> SmolStr {
		match self.series.len() {
			1 => SmolStr::default(),
			_ => series.full_name(),
		}
	}
}
