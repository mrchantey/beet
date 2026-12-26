//! Composing the scripts a page carries from the files they are written in.
use crate::prelude::*;

/// `source` without its comments and every space and line break its tokens do
/// not need, most of what a documented file weighs. No name or literal is
/// rewritten, and a line break that may end a statement stays, so the script
/// does what its file says.
pub fn compact(source: &str) -> String { Compact::default().read(source) }

/// The script [`compact`] has written so far.
#[derive(Default)]
struct Compact {
	out: String,
	/// What was between the last token and the next one, the widest of it.
	gap: Gap,
}

/// What stands between two tokens.
#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
	#[default]
	None,
	Space,
	Line,
}

impl Compact {
	/// Tokens no space beside is ever needed.
	const PUNCTUATION: &'static str = "{}()[],;:?=&|!";
	/// Ends of a line whose statement goes on.
	const OPENS: &'static str = "{([,;=?:&|";
	/// Starts of a line going on with the statement before it, or ending it.
	const CLOSES: &'static str = ")]},.?:&|=";

	fn read(mut self, source: &str) -> String {
		let mut rest = source;
		while let Some(next) = rest.chars().next() {
			let len = if next.is_whitespace() {
				self.widen(&rest[..next.len_utf8()]);
				next.len_utf8()
			} else if rest.starts_with("//") {
				rest.find('\n').unwrap_or(rest.len())
			} else if rest.starts_with("/*") {
				let len = rest.find("*/").map_or(rest.len(), |end| end + 2);
				self.widen(&rest[..len]);
				len
			} else {
				let len = match next {
					'"' | '\'' => Self::quoted(rest, next),
					'`' => Self::template(rest),
					'/' if self.expects_value() => Self::pattern(rest),
					_ => next.len_utf8(),
				};
				self.push(&rest[..len]);
				len
			};
			rest = &rest[len..];
		}
		self.out
	}

	/// The gap before the next token is at least `text`, blank or a comment.
	fn widen(&mut self, text: &str) {
		self.gap = self.gap.max(match text.contains('\n') {
			true => Gap::Line,
			false => Gap::Space,
		});
	}

	/// Write `token`, after what of the gap before it is needed.
	fn push(&mut self, token: &str) {
		let gap = core::mem::take(&mut self.gap);
		let is_any = |set: &str, char: Option<char>| {
			char.is_none_or(|char| set.contains(char))
		};
		let (last, first) = (self.out.chars().last(), token.chars().next());
		let is_arrow = self.out.ends_with("=>");
		match gap {
			Gap::Line
				if !is_arrow
					&& !is_any(Self::OPENS, last)
					&& !is_any(Self::CLOSES, first) =>
			{
				self.out.push('\n')
			}
			Gap::Space
				if !is_arrow
					&& !is_any(Self::PUNCTUATION, last)
					&& !is_any(Self::PUNCTUATION, first) =>
			{
				self.out.push(' ')
			}
			_ => {}
		}
		self.out.push_str(token);
		self.bare_param();
	}

	/// An arrow just written takes its one plain param bare, `(one)=>` as
	/// `one=>`.
	fn bare_param(&mut self) {
		let is_name = |char: char| {
			char.is_ascii_alphanumeric() || matches!(char, '_' | '$')
		};
		let Some(params) = self.out.strip_suffix(")=>") else {
			return;
		};
		let before = params.trim_end_matches(is_name);
		let name = &params[before.len()..];
		let Some(before) = before.strip_suffix('(') else {
			return;
		};
		if name.is_empty() {
			return;
		}
		// `async (one) =>` still says two words
		let apart = match before.ends_with(is_name) {
			true => " ",
			false => "",
		};
		self.out = format!("{before}{apart}{name}=>");
	}

	/// Whether a value may start here, so a `/` opens a pattern and divides
	/// nothing.
	fn expects_value(&self) -> bool {
		self.out
			.chars()
			.last()
			.is_none_or(|last| "{([,;=?:&|!>".contains(last))
			|| self.out.ends_with("return")
	}

	/// The length of the literal opening `text`, up to the next `quote` that
	/// is not escaped.
	fn quoted(text: &str, quote: char) -> usize {
		let mut is_escaped = false;
		text.char_indices()
			.skip(1)
			.find(|(_, char)| {
				let ends = *char == quote && !is_escaped;
				is_escaped = *char == '\\' && !is_escaped;
				ends
			})
			.map_or(text.len(), |(end, _)| end + quote.len_utf8())
	}

	/// The length of the template opening `text`, those within its
	/// expressions included.
	fn template(text: &str) -> usize {
		let mut len = 1;
		let mut depth = 0;
		while let Some(next) = text[len..].chars().next() {
			let rest = &text[len..];
			len += match next {
				'\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
				'`' if depth == 0 => return len + 1,
				'`' => Self::template(rest),
				'$' if rest.starts_with("${") => {
					depth += 1;
					2
				}
				'{' if depth > 0 => {
					depth += 1;
					1
				}
				'}' if depth > 0 => {
					depth -= 1;
					1
				}
				'"' | '\'' if depth > 0 => Self::quoted(rest, next),
				_ => next.len_utf8(),
			};
		}
		len
	}

	/// The length of the regular expression opening `text`, less its flags.
	fn pattern(text: &str) -> usize {
		let (mut is_escaped, mut in_class) = (false, false);
		text.char_indices()
			.skip(1)
			.find(|(_, char)| {
				if core::mem::take(&mut is_escaped) {
					return false;
				}
				match char {
					'\\' => is_escaped = true,
					'[' => in_class = true,
					']' => in_class = false,
					'/' => return !in_class,
					_ => {}
				}
				false
			})
			.map_or(text.len(), |(end, _)| end + 1)
	}
}

/// `text` as a literal of a script in a page, where no `<` of its own ends the
/// element.
pub fn literal(text: &str) -> String {
	format!("{text:?}").replace('<', "\\u003c")
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn keeps_code_alone() {
		for (source, expected) in [
			(
				"// a file\n\n/** One\n * two. */\nconst one = {\n\ttwo, // too\n};\n\t/** Three. */\n\tone();\n",
				"const one={two,};one();",
			),
			// a statement a line break may end keeps it
			("one()\ntwo()\n", "one()\ntwo()"),
			("one\n\t.two(\n\t\t3,\n\t)", "one.two(3,)"),
			// what would read as another token stays apart
			("return a + +b - -c", "return a + +b - -c"),
			(
				"async (one) => {\n\tawait one;\n}",
				"async one=>{await one;}",
			),
			// a literal is no code
			(
				"const url = \"https://a.b/c , d\"; x = 'it\\'s // so';",
				"const url=\"https://a.b/c , d\";x='it\\'s // so';",
			),
			(
				"const text = `a , ${ one(`b , c`, \"}\") } // d`;",
				"const text=`a , ${ one(`b , c`, \"}\") } // d`;",
			),
			(
				"return /^[/ , ]\\/ , $/.test(one / two / three);",
				"return /^[/ , ]\\/ , $/.test(one / two / three);",
			),
		] {
			compact(source).xpect_eq(expected);
		}
	}
}
