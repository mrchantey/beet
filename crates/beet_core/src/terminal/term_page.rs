//! A page of plain text laid out for a terminal: headings, wrapped paragraphs
//! and a row per name beside what it does.
use crate::prelude::*;
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;

/// A page of text for whoever ran a command, wrapped to a width and painted
/// where the terminal takes color, reading the same with none.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut page = TermPage::new(60);
/// page.heading("Routes").rows([("list", "Lists each name."), ("add", "")]);
/// page.finish().xpect_eq("Routes\n  list  Lists each name.\n  add\n");
/// ```
#[derive(Debug, Clone)]
pub struct TermPage {
	width: usize,
	is_colored: bool,
	text: String,
}

impl TermPage {
	/// The widest a line runs however wide the terminal, past which prose
	/// reads poorly.
	pub const MAX_WIDTH: usize = 100;
	/// The narrowest a row's text may be beside its name, which it goes
	/// beneath otherwise.
	const MIN_TEXT: usize = 28;
	/// The most a row's name pushes the text of the others over: a longer one
	/// has its own text beneath it.
	const MAX_NAME: usize = 28;

	/// An empty page `width` columns wide, in no color.
	pub fn new(width: usize) -> Self {
		Self {
			width: width.clamp(1, Self::MAX_WIDTH),
			is_colored: false,
			text: String::new(),
		}
	}

	/// Set whether the page is painted.
	pub fn with_color(mut self, is_colored: bool) -> Self {
		self.is_colored = is_colored;
		self
	}

	/// The columns a line may take.
	pub fn width(&self) -> usize { self.width }

	/// `text` in `style` where the page is painted.
	pub fn paint(&self, style: TermStyle, text: &str) -> String {
		match self.is_colored {
			true => style.paint(text).to_string(),
			false => text.to_string(),
		}
	}

	/// Add `text` as it is, on lines of its own.
	pub fn line(&mut self, text: impl AsRef<str>) -> &mut Self {
		self.text.push_str(text.as_ref().trim_end());
		self.text.push('\n');
		self
	}

	/// Add an empty line, unless the page is at its top.
	pub fn gap(&mut self) -> &mut Self {
		match self.text.is_empty() {
			true => self,
			false => self.line(""),
		}
	}

	/// Start a section named `text`.
	pub fn heading(&mut self, text: &str) -> &mut Self {
		let heading = self.paint(TermStyle::new().bold(), text);
		self.gap().line(heading)
	}

	/// Add `text` wrapped to the page.
	pub fn paragraph(&mut self, text: &str) -> &mut Self {
		for line in Self::wrap(text, self.width) {
			self.line(line);
		}
		self
	}

	/// Add a row per name beside its text, their texts in one column, or each
	/// beneath its name where the page is too narrow for both.
	pub fn rows<Name: AsRef<str>, Text: AsRef<str>>(
		&mut self,
		rows: impl IntoIterator<Item = (Name, Text)>,
	) -> &mut Self {
		let rows = rows.into_iter().collect::<Vec<_>>();
		let column = rows
			.iter()
			.map(|(name, _)| name.as_ref().chars().count())
			.filter(|length| *length <= Self::MAX_NAME)
			.max()
			.unwrap_or_default()
			+ 4;
		let is_beside = column + Self::MIN_TEXT <= self.width;
		let indent = if is_beside { column } else { 6 };
		for (name, text) in rows {
			let name = name.as_ref();
			let length = name.chars().count();
			let mut row = format!("  {}", self.paint(TermStyle::cyan(), name));
			let mut lines = Self::wrap(
				text.as_ref(),
				self.width.saturating_sub(indent).max(1),
			)
			.into_iter();
			if is_beside && length + 4 <= column {
				row.push_str(&" ".repeat(column - 2 - length));
				row.push_str(&lines.next().unwrap_or_default());
			}
			self.line(row);
			for line in lines {
				self.line(format!("{}{line}", " ".repeat(indent)));
			}
		}
		self
	}

	/// The page as text, each line ended.
	pub fn finish(self) -> String { self.text }

	/// `text` in lines of at most `width` columns, broken between words, one
	/// longer than a line left whole.
	pub fn wrap(text: &str, width: usize) -> Vec<String> {
		let mut lines = Vec::<String>::new();
		for word in text.split_whitespace() {
			match lines.last_mut() {
				Some(line)
					if line.chars().count() + 1 + word.chars().count()
						<= width =>
				{
					line.push(' ');
					line.push_str(word);
				}
				_ => lines.push(word.to_string()),
			}
		}
		lines
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn page(width: usize) -> TermPage {
		let mut page = TermPage::new(width);
		page.paragraph("What the program does for whoever runs it.")
			.heading("Flags")
			.rows([
				(
					"--port",
					"The port a server listens on, unless it is named.",
				),
				("--host", ""),
			]);
		page
	}

	/// A row's text wraps in its own column, or beneath its name where there
	/// is no room beside it, and no line passes the width.
	#[crate::test]
	fn wraps_to_the_width() {
		page(50).finish().xpect_eq(
			"What the program does for whoever runs it.\n\
			 \nFlags\n\
			 \x20 --port  The port a server listens on, unless it\n\
			 \x20         is named.\n\
			 \x20 --host\n",
		);
		let narrow = page(30).finish();
		narrow
			.lines()
			.all(|line| line.chars().count() <= 30)
			.xpect_true();
		narrow.xpect_contains("  --port\n      The port a server\n");
	}

	/// Color changes nothing but the color.
	#[crate::test]
	fn color_is_all_that_paint_adds() {
		let mut painted = TermPage::new(50).with_color(true);
		painted.heading("Flags").rows([("--port", "A port.")]);
		let painted = painted.finish();
		painted.clone().xpect_contains("\x1b[");
		let mut plain = TermPage::new(50);
		plain.heading("Flags").rows([("--port", "A port.")]);
		plain
			.finish()
			.xnot()
			.xpect_contains("\x1b[")
			.xpect_contains("  --port  A port.\n");
	}
}
