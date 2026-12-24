//! [`ChartSlots`], where along a chart each period or category sits.
use crate::prelude::*;

/// The periods or the categories of a chart in the order drawn, each with
/// its place along it.
///
/// Labels that are all dates, or all spans of them, are periods, spaced by
/// the time between them: `2021`, `2021-03`, `2021-03-14`, a financial year
/// (`2021-22`, where each label is one) or an EDTF span (`2021-07/2022-06`).
/// Any other label makes them all categories, evenly spaced as written.
///
/// Years and months that otherwise run regularly are given the periods they
/// skip, which hold no figure:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_vector::prelude::*;
/// ChartSlots::read(&["2019", "2020", "2022"])
/// 	.iter()
/// 	.map(|slot| slot.label.as_str())
/// 	.collect::<Vec<_>>()
/// 	.xpect_eq(vec!["2019", "2020", "2021", "2022"]);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Deref)]
pub struct ChartSlots {
	/// Each slot, in the order drawn.
	#[deref]
	slots: Vec<ChartSlot>,
	/// Whether they are periods rather than categories.
	is_time: bool,
}

/// One period or category of a chart.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSlot {
	/// The period or category as written.
	pub label: SmolStr,
	/// Which of the labels read it is, `None` for a period none named.
	pub source: Option<usize>,
	/// Where it begins, in days for a period.
	pub start: f64,
	/// Where it ends.
	pub end: f64,
}

impl ChartSlot {
	/// The middle of it, where a level in it is drawn.
	pub fn middle(&self) -> f64 { (self.start + self.end) / 2. }
}

/// A period read from its label.
#[derive(Debug, Clone, Copy)]
struct Period {
	start: f64,
	end: f64,
	/// The count of its years or months, for one that runs in steps of them.
	step: Option<(PeriodUnit, i64)>,
}

/// What a period that runs regularly is a count of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeriodUnit {
	Year,
	/// A year named by both the years it falls in, `2021-22`, and the mark
	/// between them.
	FinancialYear(char),
	Month,
}

impl PeriodUnit {
	/// The label of its `count`th.
	fn label(self, count: i64) -> SmolStr {
		match self {
			Self::Year => Year::new(count).to_string(),
			Self::FinancialYear(mark) => {
				format!("{count}{mark}{:02}", (count + 1).rem_euclid(100))
			}
			Self::Month => {
				let year = Year::new(count.div_euclid(12));
				format!("{year}-{:02}", count.rem_euclid(12) + 1)
			}
		}
		.into()
	}

	/// Its `count`th as a period.
	fn period(self, count: i64) -> Option<Period> {
		let date = match self {
			Self::Year | Self::FinancialYear(_) => {
				PrecisionDate::Year(Year::new(count))
			}
			Self::Month => PrecisionDate::parse(&self.label(count)).ok()?,
		};
		Period {
			step: Some((self, count)),
			..Period::of(date, date)?
		}
		.xsome()
	}
}

impl Period {
	/// The most periods a chart fills in, past which the labels are not a
	/// run of anything.
	const MOST_FILLED: i64 = 1000;

	/// From the start of `first` through the end of `last`, in days.
	fn of(first: PrecisionDate, last: PrecisionDate) -> Option<Self> {
		let days = |instant: Result<Timestamp>| {
			Some(instant.ok()?.millis() as f64 / Date::MILLIS_PER_DAY as f64)
		};
		Self {
			start: days(first.timestamp())?,
			end: days(last.end_timestamp())?,
			step: None,
		}
		.xsome()
	}

	/// The period `label` names, `None` where it names none.
	fn read(label: &str) -> Option<Self> {
		if let Ok(date) = PrecisionDate::parse(label) {
			return match date {
				PrecisionDate::Year(year) => {
					PeriodUnit::Year.period(year.year())
				}
				PrecisionDate::YearMonth(month) => {
					PeriodUnit::Month.period(month.months())
				}
				date => Self::of(date, date),
			};
		}
		let range = DateRange::parse(label).ok()?;
		Self::of(range.start, range.end?)
	}

	/// The financial year `label` names, ie `2021-22` or `2021/22`.
	fn read_financial(label: &str) -> Option<Self> {
		let (first, last) = label.split_at_checked(4)?;
		let mark = last.chars().next()?;
		let year = first.parse::<i64>().ok()?;
		let unit = PeriodUnit::FinancialYear(mark);
		(matches!(mark, '-' | '/' | '–') && unit.label(year) == label)
			.then(|| unit.period(year))
			.flatten()
	}

	/// Every label's period, `None` where any names none. A financial year
	/// also reads as a month, `2010-11` as November, so several labels that
	/// all could be years are.
	fn read_all(labels: &[&str]) -> Option<Vec<Self>> {
		let all = |read: fn(&str) -> Option<Self>| {
			labels.iter().copied().map(read).collect::<Option<Vec<_>>>()
		};
		(labels.len() > 1)
			.then(|| all(Self::read_financial))
			.flatten()
			.or_else(|| all(Self::read))
	}
}

impl ChartSlots {
	/// Where each of `labels` sits, and the periods they skip.
	pub fn read<Label: AsRef<str>>(labels: &[Label]) -> Self {
		let labels = labels
			.iter()
			.map(|label| label.as_ref().trim())
			.collect::<Vec<_>>();
		let Some(periods) = (!labels.is_empty())
			.then(|| Period::read_all(&labels))
			.flatten()
		else {
			return Self {
				slots: labels
					.into_iter()
					.enumerate()
					.map(|(index, label)| ChartSlot {
						label: label.into(),
						source: Some(index),
						start: index as f64,
						end: index as f64 + 1.,
					})
					.collect(),
				is_time: false,
			};
		};
		let mut slots = labels
			.into_iter()
			.zip(&periods)
			.enumerate()
			.map(|(index, (label, period))| ChartSlot {
				label: label.into(),
				source: Some(index),
				start: period.start,
				end: period.end,
			})
			.collect::<Vec<_>>();
		slots.extend(Self::skipped(&periods));
		slots.sort_by(|first, second| {
			first
				.start
				.total_cmp(&second.start)
				.then(first.end.total_cmp(&second.end))
		});
		Self::widen_instants(&mut slots);
		Self {
			slots,
			is_time: true,
		}
	}

	/// Whether they are periods, spaced by the time between them, rather than
	/// categories.
	pub fn is_time(&self) -> bool { self.is_time }

	/// How far along the whole chart `position` is, from 0 to 1.
	pub fn fraction(&self, position: f64) -> f64 {
		let start = self
			.iter()
			.map(|slot| slot.start)
			.fold(f64::INFINITY, f64::min);
		let end = self
			.iter()
			.map(|slot| slot.end)
			.fold(f64::NEG_INFINITY, f64::max);
		match end > start {
			true => (position - start) / (end - start),
			false => 0.5,
		}
	}

	/// Which slots are named along an axis: every one, every other or as many
	/// evenly between as leave each room, `extent` giving where the name of
	/// one starts and ends.
	pub(super) fn named(
		&self,
		extent: impl Fn(&ChartSlot) -> (f32, f32),
	) -> Vec<&ChartSlot> {
		[1, 2, 5, 10, 20, 25, 50, 100, 250, 500, 1000]
			.into_iter()
			.map(|step| self.iter().step_by(step).collect::<Vec<_>>())
			.find(|named| {
				named
					.windows(2)
					.all(|pair| extent(pair[0]).1 <= extent(pair[1]).0)
			})
			.unwrap_or_else(|| self.iter().take(1).collect())
	}

	/// The periods between `periods` that none of them name: each year or
	/// month a regular run steps over, and each hole between two spans.
	fn skipped(periods: &[Period]) -> Vec<ChartSlot> {
		let mut periods = periods.to_vec();
		periods.sort_by(|first, second| first.start.total_cmp(&second.start));
		let counts = periods
			.iter()
			.map(|period| period.step)
			.collect::<Option<Vec<_>>>()
			.filter(|counts| {
				counts.iter().all(|(unit, _)| *unit == counts[0].0)
			});
		let pairs = periods.windows(2);
		if let Some(counts) = counts {
			let unit = counts[0].0;
			let Some(step) = Self::usual_step(&counts) else {
				return Vec::new();
			};
			return counts
				.windows(2)
				.filter(|pair| {
					(pair[1].1 - pair[0].1) / step <= Period::MOST_FILLED
				})
				.flat_map(|pair| {
					(1..)
						.map(move |index| pair[0].1 + index * step)
						.take_while(|count| *count < pair[1].1)
				})
				.filter_map(|count| {
					let period = unit.period(count)?;
					ChartSlot {
						label: unit.label(count),
						source: None,
						start: period.start,
						end: period.end,
					}
					.xsome()
				})
				.collect();
		}
		// spans meet end to end, where days and instants are only samples
		let is_span = |period: &Period| {
			period.step.is_some() || period.end - period.start > 1.
		};
		pairs
			.filter(|pair| {
				is_span(&pair[0])
					&& is_span(&pair[1])
					&& pair[1].start > pair[0].end
			})
			.map(|pair| {
				let day = |days: f64| Date::default().add_days(days as i64);
				ChartSlot {
					label: format!(
						"{}/{}",
						day(pair[0].end),
						day(pair[1].start - 1.)
					)
					.into(),
					source: None,
					start: pair[0].end,
					end: pair[1].start,
				}
			})
			.collect()
	}

	/// The commonest step between `counts`, the smallest of a tie.
	fn usual_step(counts: &[(PeriodUnit, i64)]) -> Option<i64> {
		let mut steps = counts
			.windows(2)
			.map(|pair| pair[1].1 - pair[0].1)
			.filter(|step| *step > 0)
			.collect::<Vec<_>>();
		steps.sort_unstable();
		steps
			.chunk_by(|first, second| first == second)
			// the last of a tie is kept, so the smallest is given last
			.rev()
			.max_by_key(|run| run.len())
			.map(|run| run[0])
	}

	/// Gives an instant, which covers no time, the least time between two
	/// slots, so a total at one has somewhere to be.
	fn widen_instants(slots: &mut [ChartSlot]) {
		let least = slots
			.windows(2)
			.map(|pair| pair[1].start - pair[0].start)
			.filter(|step| *step > 0.)
			.fold(f64::INFINITY, f64::min);
		let least = match least.is_finite() {
			true => least,
			false => 1.,
		};
		for slot in slots.iter_mut().filter(|slot| slot.end <= slot.start) {
			slot.start -= least / 2.;
			slot.end = slot.start + least;
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Each slot's label, those no label named in brackets.
	fn labels(labels: &[&str]) -> Vec<String> {
		ChartSlots::read(labels)
			.iter()
			.map(|slot| match slot.source {
				Some(_) => slot.label.to_string(),
				None => format!("({})", slot.label),
			})
			.collect()
	}

	/// A run of years or months is given the ones it skips, by its usual
	/// step, and one that never runs regularly is given none.
	#[beet_core::test]
	fn finds_skipped_periods() {
		labels(&["2019", "2021", "2022"])
			.xpect_eq(vec!["2019", "(2020)", "2021", "2022"]);
		labels(&["1990", "2000", "2020"])
			.xpect_eq(vec!["1990", "2000", "(2010)", "2020"]);
		labels(&["2021-11", "2021-12", "2022-02"]).xpect_eq(vec![
			"2021-11",
			"2021-12",
			"(2022-01)",
			"2022-02",
		]);
		labels(&["2009-10", "2010-11", "2012-13"]).xpect_eq(vec![
			"2009-10",
			"2010-11",
			"(2011-12)",
			"2012-13",
		]);
		labels(&["2021-01-02", "2021-01-03", "2021-01-09"])
			.len()
			.xpect_eq(3);
		labels(&["2020-07/2021-06", "2022-07/2023-06"]).xpect_eq(vec![
			"2020-07/2021-06",
			"(2021-07-01/2022-06-30)",
			"2022-07/2023-06",
		]);
	}

	/// Periods sit by the time between them, in order whatever order they
	/// were written in, and a label that is no date makes them categories.
	#[beet_core::test]
	fn spaces_periods_by_time() {
		let slots = ChartSlots::read(&["2024", "2023"]);
		slots.is_time().xpect_true();
		slots[0].label.as_str().xpect_eq("2023");
		slots[0].source.xpect_eq(Some(1));
		(slots[1].end - slots[1].start).xpect_eq(366.);
		slots.fraction(slots[1].start).xpect_close(365. / 731.);
		let slots = ChartSlots::read(&["2024", "Golden"]);
		slots.is_time().xpect_false();
		slots[1].middle().xpect_eq(1.5);
	}
}
