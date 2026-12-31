use crate::prelude::*;

/// Reads numbers out of the text of an svg attribute, where a separator is
/// any run of whitespace with at most one comma, or nothing at all where the
/// next number cannot be part of the last, ie `1-2` and `.5.5`.
pub struct SvgScanner<'a> {
	rest: &'a str,
}

impl<'a> SvgScanner<'a> {
	/// A scanner at the first character of `text` that is not whitespace.
	pub fn new(text: &'a str) -> Self {
		Self {
			rest: text.trim_start(),
		}
	}

	/// The parts of `text` between each `separator` outside any brackets or
	/// quotes, trimmed.
	pub fn split(text: &str, separator: char) -> Vec<&str> {
		let (mut depth, mut quote) = (0usize, None);
		text.split(|ch: char| {
			match (quote, ch) {
				(Some(open), _) if open == ch => quote = None,
				(Some(_), _) => {}
				(None, '"' | '\'') => quote = Some(ch),
				(None, '(') => depth += 1,
				(None, ')') => depth = depth.saturating_sub(1),
				_ => {}
			}
			ch == separator && depth == 0 && quote.is_none()
		})
		.map(str::trim)
		.collect()
	}

	/// Every number in `text`, `None` where it holds anything else.
	pub fn numbers(text: &'a str) -> Option<Vec<f32>> {
		let mut scanner = Self::new(text);
		let mut numbers = Vec::new();
		while !scanner.is_done() {
			numbers.push(scanner.number()?);
			scanner.skip_separator();
		}
		Some(numbers)
	}

	/// Every function of a `transform` list in `text`, by name, each argument
	/// with its unit, empty for a plain number. `None` where it holds anything
	/// else.
	pub fn functions(
		text: &'a str,
	) -> Option<Vec<(&'a str, Vec<(f32, &'a str)>)>> {
		let mut scanner = Self::new(text);
		let mut functions = Vec::new();
		while !scanner.is_done() {
			let name = scanner.take(|ch| ch.is_ascii_alphabetic());
			scanner.skip_space();
			if name.is_empty() || !scanner.eat('(') {
				return None;
			}
			scanner.skip_space();
			let mut arguments = Vec::new();
			while !scanner.eat(')') {
				let number = scanner.number()?;
				let unit =
					scanner.take(|ch| ch.is_ascii_alphabetic() || ch == '%');
				arguments.push((number, unit));
				scanner.skip_separator();
			}
			functions.push((name, arguments));
			scanner.skip_separator();
		}
		Some(functions)
	}

	/// Whether nothing is left.
	pub fn is_done(&self) -> bool { self.rest.is_empty() }

	/// What is left.
	pub fn rest(&self) -> &'a str { self.rest }

	/// Skips whitespace.
	pub fn skip_space(&mut self) { self.rest = self.rest.trim_start(); }

	/// Skips what may stand between two numbers.
	pub fn skip_separator(&mut self) {
		self.skip_space();
		// a comma ends nothing, so one with nothing after it is left to fail
		if let Some(rest) = self.rest.strip_prefix(',')
			&& !rest.trim_start().is_empty()
		{
			self.rest = rest.trim_start();
		}
	}

	/// Takes `ch` if it is next.
	pub fn eat(&mut self, ch: char) -> bool {
		match self.rest.strip_prefix(ch) {
			Some(rest) => {
				self.rest = rest;
				true
			}
			None => false,
		}
	}

	/// Takes every leading character that `is_part`.
	pub fn take(&mut self, is_part: impl Fn(char) -> bool) -> &'a str {
		let end = self
			.rest
			.find(|ch: char| !is_part(ch))
			.unwrap_or(self.rest.len());
		let (taken, rest) = self.rest.split_at(end);
		self.rest = rest;
		taken
	}

	/// Takes a number as svg writes one, ie `-1.5e3` or `.5`.
	pub fn number(&mut self) -> Option<f32> {
		let bytes = self.rest.as_bytes();
		let digits = |from: usize| {
			bytes[from..]
				.iter()
				.take_while(|byte| byte.is_ascii_digit())
				.count()
		};
		let sign = |index: usize| {
			matches!(bytes.get(index), Some(b'+' | b'-')) as usize
		};
		let mut end = sign(0);
		let whole = digits(end);
		end += whole;
		let mut fraction = 0;
		if bytes.get(end) == Some(&b'.') {
			fraction = digits(end + 1);
			end += 1 + fraction;
		}
		if whole + fraction == 0 {
			return None;
		}
		// an exponent only where digits follow, since `1em` is a length
		if let Some(b'e' | b'E') = bytes.get(end) {
			let start = end + 1 + sign(end + 1);
			if start < bytes.len() && digits(start) > 0 {
				end = start + digits(start);
			}
		}
		let (number, rest) = self.rest.split_at(end);
		self.rest = rest;
		number
			.parse::<f32>()
			.ok()
			.filter(|number| number.is_finite())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn reads_numbers() {
		for (text, expected) in [
			("", vec![]),
			("1 2", vec![1., 2.]),
			(" 1 , 2 ", vec![1., 2.]),
			("1-2", vec![1., -2.]),
			(".5.5", vec![0.5, 0.5]),
			("+1.e2", vec![100.]),
			("1e-1", vec![0.1]),
		] {
			SvgScanner::numbers(text).unwrap().xpect_eq(expected);
		}
		for text in ["one", "1,,2", "1,", "1em", "-", ".", "1e", "1e99"] {
			SvgScanner::numbers(text).xpect_none();
		}
	}

	#[crate::test]
	fn reads_functions() {
		SvgScanner::functions("translate(10-5), rotate(45deg)")
			.unwrap()
			.xpect_eq(vec![
				("translate", vec![(10., ""), (-5., "")]),
				("rotate", vec![(45., "deg")]),
			]);
		for text in ["none", "scale(2", "(2)", "scale(a)"] {
			SvgScanner::functions(text).xpect_none();
		}
	}

	#[crate::test]
	fn splits_outside_brackets() {
		SvgScanner::split("a:url(x;y);b:';'; c", ';').xpect_eq(vec![
			"a:url(x;y)",
			"b:';'",
			"c",
		]);
	}
}
