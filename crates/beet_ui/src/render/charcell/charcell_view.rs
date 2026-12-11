use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A painted page as a review compares it, read from its cell buffer: each
/// row's text, the [`CharcellRenderer`]'s plain charcell, and the style of
/// every cell it paints, so two renders compare by glyph and by color.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// let red = CharcellView::from_rows([("Borscht", VisualStyle::new().bold())]);
/// let blue = CharcellView::from_rows([("Borscht", VisualStyle::new())]);
/// let delta = red.diff(&blue);
/// delta.text.xpect_eq("");
/// delta.restyled.len().xpect_eq(1);
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CharcellView {
	rows: Vec<CharcellRow>,
}

/// One row of a [`CharcellView`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CharcellRow {
	/// The row's glyphs, trailing blanks trimmed.
	pub text: String,
	/// The style each cell paints in, one per column up to the row's last
	/// glyph or fill, a blank cell's the default.
	pub styles: Vec<VisualStyle>,
}

/// What changed between two [`CharcellView`]s.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CharcellDelta {
	/// The rows' text as a unified diff ([`diff_ext::unified`]), empty where
	/// no glyph moved.
	pub text: String,
	/// Each run of rows both views hold with the same text but cells
	/// painted otherwise, so a theme change shows as colors moved with no
	/// text moved.
	pub restyled: Vec<RowRestyle>,
}

/// A run of adjacent rows painted otherwise in the same ways, as a
/// [`CharcellDelta`] reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct RowRestyle {
	/// The run's first row in the second view, from one.
	pub first: usize,
	/// Its last row.
	pub last: usize,
	/// How many of its cells changed style.
	pub cells: usize,
	/// Each distinct change, the style before and after as
	/// [`VisualStyle::summary`] words it.
	pub styles: Vec<(String, String)>,
}

impl CharcellView {
	/// The lines of a diff kept around each change.
	const CONTEXT: usize = 2;

	/// A view of `rows`, each text painted in one style.
	pub fn from_rows<'a>(
		rows: impl IntoIterator<Item = (&'a str, VisualStyle)>,
	) -> Self {
		Self {
			rows: rows
				.into_iter()
				.map(|(text, style)| CharcellRow {
					text: text.trim_end().to_string(),
					styles: text.chars().map(|_| style.clone()).collect(),
				})
				.collect(),
		}
	}

	/// The first `height` rows of a row-major `cells` grid `width` wide.
	pub(super) fn from_cells(
		cells: &[Cell],
		width: usize,
		height: usize,
	) -> Self {
		let rows = (0..height)
			.map(|y| {
				let (mut text, mut styles) = (String::new(), Vec::new());
				for cell in (0..row_render_end(cells, width, y))
					.map(|x| &cells[y * width + x])
					// a wide glyph's trailing column paints nothing of its own
					.filter(|cell| !cell.is_wide_continuation())
				{
					text.push_str(cell.symbol_str());
					styles.push(match cell.symbol.is_some() {
						true => cell.style.clone(),
						false => VisualStyle::DEFAULT,
					});
				}
				CharcellRow {
					text: text.trim_end().to_string(),
					styles,
				}
			})
			.collect();
		Self { rows }
	}

	/// Each row.
	pub fn rows(&self) -> &[CharcellRow] { &self.rows }

	/// The view as plain charcell, every row a line ending at its last
	/// glyph.
	pub fn text(&self) -> String {
		self.rows
			.iter()
			.map(|row| format!("{}\n", row.text))
			.collect()
	}

	/// Each row's text passed through `func`, ie masking what differs on
	/// every build.
	pub fn map_text(mut self, func: impl Fn(&str) -> String) -> Self {
		for row in &mut self.rows {
			row.text = func(&row.text);
		}
		self
	}

	/// What changed from this view to `after`: the text as a unified diff,
	/// then each row both hold with the same text painted otherwise.
	pub fn diff(&self, after: &Self) -> CharcellDelta {
		let (first, second) = (
			self.rows.iter().map(|row| &row.text).collect::<Vec<_>>(),
			after.rows.iter().map(|row| &row.text).collect::<Vec<_>>(),
		);
		let mut restyled = Vec::<RowRestyle>::new();
		for restyle in diff_ext::common(&first, &second)
			.into_iter()
			.filter_map(|(i, j)| self.rows[i].restyle(&after.rows[j], j + 1))
		{
			// a run of adjacent rows changed alike reads as one
			match restyled.last_mut() {
				Some(last)
					if last.last + 1 == restyle.first
						&& last.styles == restyle.styles =>
				{
					last.last = restyle.first;
					last.cells += restyle.cells;
				}
				_ => restyled.push(restyle),
			}
		}
		CharcellDelta {
			text: diff_ext::unified(&self.text(), &after.text(), Self::CONTEXT),
			restyled,
		}
	}
}

impl CharcellRow {
	/// How `after`, row `row` of its view, paints this row's cells
	/// otherwise, `None` where every cell keeps its style.
	fn restyle(&self, after: &Self, row: usize) -> Option<RowRestyle> {
		let (mut cells, mut styles) = (0, Vec::<(String, String)>::new());
		for column in 0..self.styles.len().max(after.styles.len()) {
			let style = |row: &Self| {
				row.styles.get(column).cloned().unwrap_or_default()
			};
			let (from, to) = (style(self), style(after));
			if from == to {
				continue;
			}
			cells += 1;
			let change = (from.summary(), to.summary());
			if !styles.contains(&change) {
				styles.push(change);
			}
		}
		(cells > 0).then(|| RowRestyle {
			first: row,
			last: row,
			cells,
			styles,
		})
	}
}

impl CharcellDelta {
	/// Whether neither a glyph nor a style moved.
	pub fn is_empty(&self) -> bool {
		self.text.is_empty() && self.restyled.is_empty()
	}
}

impl core::fmt::Display for RowRestyle {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let styles = self
			.styles
			.iter()
			.map(|(from, to)| format!("{from} -> {to}"))
			.collect::<Vec<_>>()
			.join(", ");
		match self.first == self.last {
			true => write!(f, "row {}", self.first)?,
			false => write!(f, "rows {}-{}", self.first, self.last)?,
		}
		write!(f, ": {} cells restyled, {styles}", self.cells)
	}
}

impl core::fmt::Display for CharcellDelta {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.text)?;
		for restyle in &self.restyled {
			writeln!(f, "{restyle}")?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn view(rows: &[(&str, VisualStyle)]) -> CharcellView {
		CharcellView::from_rows(
			rows.iter().map(|(text, style)| (*text, style.clone())),
		)
	}

	/// A recolor moves no glyph and reports its row once per change.
	#[beet_core::test]
	fn reports_a_recolor_as_a_restyle() {
		let plain = VisualStyle::new();
		let before = view(&[
			("Borscht", plain.clone().fg(Color::srgb(1., 0., 0.))),
			("soup", plain.clone()),
		]);
		let after = view(&[
			("Borscht", plain.clone().fg(Color::srgb(0., 0., 1.))),
			("soup", plain),
		]);
		let delta = before.diff(&after);
		delta.text.xpect_eq("");
		delta
			.to_string()
			.xpect_eq("row 1: 7 cells restyled, fg #FF0000 -> fg #0000FF\n");
	}

	/// Adjacent rows restyled alike read as one run.
	#[beet_core::test]
	fn joins_adjacent_rows_restyled_alike() {
		let (red, blue) = (
			VisualStyle::new().fg(Color::srgb(1., 0., 0.)),
			VisualStyle::new().fg(Color::srgb(0., 0., 1.)),
		);
		view(&[
			("beet", red.clone()),
			("root", red.clone()),
			("", default()),
			("leaf", red),
		])
		.diff(&view(&[
			("beet", blue.clone()),
			("root", blue.clone()),
			("", default()),
			("leaf", blue),
		]))
		.to_string()
		.xpect_eq(
			"rows 1-2: 8 cells restyled, fg #FF0000 -> fg #0000FF\n\
				 row 4: 4 cells restyled, fg #FF0000 -> fg #0000FF\n",
		);
	}

	/// A text change is a unified diff, and a row only its text changed is
	/// no restyle.
	#[beet_core::test]
	fn reports_a_text_change_as_a_diff() {
		let plain = VisualStyle::new();
		let delta = view(&[("Borscht", plain.clone())])
			.diff(&view(&[("Beet Borscht", plain)]));
		delta.restyled.xpect_empty();
		delta
			.text
			.xpect_eq("@@ -1,1 +1,1 @@\n-Borscht\n+Beet Borscht\n");
	}
}
