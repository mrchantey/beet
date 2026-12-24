//! [`FormulaParser`], a formula's text read into its [`FormulaExpr`].
use super::*;
use beet_core::prelude::*;

/// Reads a formula by recursive descent, loosest operator first: a
/// comparison, `&`, `+` and `-`, `*` and `/`, `^`, a sign, `%`.
pub(super) struct FormulaParser<'a> {
	source: &'a str,
	/// The byte it has read to.
	position: usize,
	/// How many brackets, calls and signs it is inside.
	nesting: usize,
	/// Whether every spelling so far is one a workbook's formula may hold.
	is_portable: bool,
}

/// An expression with how many levels deep it is.
type Parsed = (FormulaExpr, usize);

impl<'a> FormulaParser<'a> {
	/// The most brackets, calls and signs one inside another.
	const MAX_NESTING: usize = 64;
	/// The most levels an expression has, `1 + 1 + 1` having two, so walking
	/// one never overflows a stack.
	const MAX_DEPTH: usize = 256;

	/// Parses `source`, answering too whether a workbook's formula says the
	/// same with the same text: slots alone, functions in capitals and no
	/// operator spelled another way.
	pub fn parse(source: &'a str) -> Result<(FormulaExpr, bool), FormulaError> {
		let mut parser = Self {
			source,
			position: 0,
			nesting: 0,
			is_portable: true,
		};
		parser.eat("=");
		let (expr, _) = parser.comparison()?;
		parser.refuse_ranges(core::slice::from_ref(&expr))?;
		parser.skip_space();
		match parser.peek() {
			None => (expr, parser.is_portable).xok(),
			Some(char) => {
				let hint = match &expr {
					FormulaExpr::Percent(_) => {
						", and a remainder is `mod(5, 3)`"
					}
					_ if char == '[' || Self::is_word_start(char) => {
						", and a name of several words is written `[Unit price]`"
					}
					_ => "",
				};
				parser.expected(&format!("an operator{hint}")).xmap(Err)
			}
		}
	}

	fn comparison(&mut self) -> Result<Parsed, FormulaError> {
		let left = self.join()?;
		let Some(operator) = self.comparison_operator() else {
			return left.xok();
		};
		let right = self.join()?;
		let compared = self.binary(operator, left, right)?;
		let end = self.position;
		if self.comparison_operator().is_some() {
			self.position = end;
			return self
				.error("one comparison at a time, ie `and(a < b, b < c)`")
				.xmap(Err);
		}
		compared.xok()
	}

	fn comparison_operator(&mut self) -> Option<FormulaOperator> {
		// the longest spelling first
		for (spelling, operator) in [
			("==", FormulaOperator::Equal),
			("!=", FormulaOperator::NotEqual),
			("<>", FormulaOperator::NotEqual),
			("<=", FormulaOperator::LessOrEqual),
			(">=", FormulaOperator::GreaterOrEqual),
			("=", FormulaOperator::Equal),
			("<", FormulaOperator::Less),
			(">", FormulaOperator::Greater),
		] {
			if self.eat(spelling) {
				self.is_portable &= spelling == operator.as_str();
				return Some(operator);
			}
		}
		None
	}

	fn join(&mut self) -> Result<Parsed, FormulaError> {
		let mut left = self.sum()?;
		while self.eat("&") {
			let right = self.sum()?;
			left = self.binary(FormulaOperator::Join, left, right)?;
		}
		left.xok()
	}

	fn sum(&mut self) -> Result<Parsed, FormulaError> {
		let mut left = self.product()?;
		loop {
			let operator = match () {
				_ if self.eat("+") => FormulaOperator::Add,
				_ if self.eat("-") => FormulaOperator::Subtract,
				_ => return left.xok(),
			};
			let right = self.product()?;
			left = self.binary(operator, left, right)?;
		}
	}

	fn product(&mut self) -> Result<Parsed, FormulaError> {
		let mut left = self.power()?;
		loop {
			let operator = match () {
				_ if self.eat("*") => FormulaOperator::Multiply,
				_ if self.eat("/") => FormulaOperator::Divide,
				_ => return left.xok(),
			};
			let right = self.power()?;
			left = self.binary(operator, left, right)?;
		}
	}

	/// A power, refusing the two a spreadsheet and mathematics read apart.
	fn power(&mut self) -> Result<Parsed, FormulaError> {
		self.skip_space();
		let is_negated = self.peek() == Some('-');
		let base = self.signed()?;
		if !self.eat("^") {
			return base.xok();
		}
		if is_negated {
			return self
				.error(
					"brackets to say which comes first, `(-2)^2` or `-(2^2)`",
				)
				.xmap(Err);
		}
		let exponent = self.signed()?;
		if self.eat("^") {
			return self
				.error(
					"brackets to say which comes first, `(2^3)^2` or `2^(3^2)`",
				)
				.xmap(Err);
		}
		self.binary(FormulaOperator::Power, base, exponent)
	}

	fn signed(&mut self) -> Result<Parsed, FormulaError> {
		if self.eat("-") {
			let (expr, depth) = self.nested(Self::signed)?;
			return self.deeper(FormulaExpr::Negate(Box::new(expr)), depth);
		}
		if self.eat("+") {
			return self.nested(Self::signed);
		}
		let (mut expr, mut depth) = self.primary()?;
		while self.eat("%") {
			(expr, depth) =
				self.deeper(FormulaExpr::Percent(Box::new(expr)), depth)?;
		}
		(expr, depth).xok()
	}

	fn primary(&mut self) -> Result<Parsed, FormulaError> {
		self.skip_space();
		match self.peek() {
			Some('(') => {
				self.position += 1;
				let inner = self.nested(Self::comparison)?;
				self.expect(")")?;
				inner.xok()
			}
			Some('"') => {
				let text = self.quoted('"')?;
				Self::leaf(FormulaExpr::Literal(text.into()))
			}
			Some('\'') => {
				let table = self.quoted('\'')?;
				self.expect("!")?;
				self.reference(Some(table.into()))
			}
			Some('[') => {
				self.is_portable = false;
				let name = self.bracketed()?;
				match self.eat_table_mark() {
					true => self.reference(Some(name)),
					false => self.column(None, name),
				}
			}
			Some(char) if char.is_ascii_digit() || char == '.' => self.number(),
			Some(char) if Self::is_word_start(char) => self.word(),
			_ => self
				.expected("a value, ie a number, `\"text\"` or a column's name")
				.xmap(Err),
		}
	}

	/// A word: a call, a table, a boolean, a slot or a column.
	fn word(&mut self) -> Result<Parsed, FormulaError> {
		let start = self.position;
		let word = self.take_word();
		if self.eat_table_mark() {
			return self.reference(Some(word.into()));
		}
		let end = self.position;
		if self.eat("(") {
			return self.call(start, word);
		}
		self.position = end;
		for (name, value) in [("TRUE", true), ("FALSE", false)] {
			if word.eq_ignore_ascii_case(name) {
				return Self::leaf(FormulaExpr::Literal(value.into()));
			}
		}
		self.position = start;
		self.reference(None)
	}

	/// What a reference names in `table`, after any `!`.
	fn reference(
		&mut self,
		table: Option<SmolStr>,
	) -> Result<Parsed, FormulaError> {
		if self.peek() == Some('[') {
			self.is_portable = false;
			let name = self.bracketed()?;
			return self.column(table, name);
		}
		let word = match self.peek() {
			Some(char) if Self::is_word_start(char) => self.take_word(),
			_ => return self.expected("a column's name or a slot").xmap(Err),
		};
		if let Some(first) = SlotReference::parse(word) {
			let target = match self.eat_adjacent(':') {
				true => match SlotReference::parse(self.take_word()) {
					Some(last) => ReferenceTarget::Range(first, last),
					None => {
						return self
							.expected("the range's last slot, ie `B2:B4`")
							.xmap(Err);
					}
				},
				false => ReferenceTarget::Slot(first),
			};
			return Self::leaf(FormulaExpr::Reference(FormulaReference {
				table,
				target,
			}));
		}
		if let Some(first) = ColumnReference::parse(word)
			&& self.eat_adjacent(':')
		{
			return match ColumnReference::parse(self.take_word()) {
				Some(last) => {
					Self::leaf(FormulaExpr::Reference(FormulaReference {
						table,
						target: ReferenceTarget::Columns(first, last),
					}))
				}
				None => {
					self.expected("the range's last column, ie `B:C`").xmap(Err)
				}
			};
		}
		if word.contains('$') {
			return self.expected("a slot after the `$`, ie `$B$3`").xmap(Err);
		}
		self.is_portable = false;
		self.column(table, word.into())
	}

	/// The column `name` of `table`, looked up by a key where one follows.
	fn column(
		&mut self,
		table: Option<SmolStr>,
		name: SmolStr,
	) -> Result<Parsed, FormulaError> {
		let (target, depth) = match self.eat_adjacent('[') {
			true => {
				let (key, depth) = self.nested(Self::comparison)?;
				self.refuse_ranges(core::slice::from_ref(&key))?;
				self.expect("]")?;
				(ReferenceTarget::Lookup(name, Box::new(key)), depth)
			}
			false => (ReferenceTarget::Column(name), 0),
		};
		self.deeper(
			FormulaExpr::Reference(FormulaReference { table, target }),
			depth,
		)
	}

	/// The call of `name`, its `(` read, which began at `start`.
	fn call(
		&mut self,
		start: usize,
		name: &str,
	) -> Result<Parsed, FormulaError> {
		// a workbook marks a function newer than its format
		let plain = name.strip_prefix(Self::NEWER).unwrap_or(name);
		self.is_portable &= plain == plain.to_ascii_uppercase()
			&& (plain.len() != name.len())
				== FormulaFunction::parse(plain)
					.is_some_and(Self::is_newer_function);
		let is_above = name.eq_ignore_ascii_case("above");
		let function = match FormulaFunction::parse(plain) {
			Some(function) => Some(function),
			None if is_above => None,
			None => {
				return Err(FormulaError::new(
					FormulaErrorCode::Name,
					format!("no function is called `{name}`"),
				));
			}
		};
		let mut args = Vec::new();
		let mut depth = 0;
		if !self.eat(")") {
			loop {
				let (arg, arg_depth) = self.nested(Self::comparison)?;
				args.push(arg);
				depth = depth.max(arg_depth);
				if self.eat(")") {
					break;
				}
				self.skip_space();
				if !self.eat(",") {
					return self.expected("`,` or `)`").xmap(Err);
				}
			}
		}
		let count = args.len();
		let is_taken = match function {
			Some(function) => {
				let (fewest, most) = function.arity();
				(fewest..=most).contains(&count)
			}
			None => count == 1,
		};
		if !is_taken {
			self.position = start;
			let takes = function
				.map(FormulaFunction::takes)
				.unwrap_or("1 value".into());
			return self
				.error(&format!("{takes} in `{name}(..)`, which has {count}"))
				.xmap(Err);
		}
		if !function.is_some_and(FormulaFunction::is_aggregate) {
			self.refuse_ranges(&args)?;
		}
		let expr = match function {
			Some(function) => FormulaExpr::Call(function, args),
			None => {
				self.is_portable = false;
				FormulaExpr::Above(Box::new(args.remove(0)))
			}
		};
		self.deeper(expr, depth)
	}

	/// What a workbook writes before a function newer than its format.
	pub const NEWER: &'static str = "_xlfn.";

	/// Whether a workbook marks `function` as [`NEWER`](Self::NEWER).
	pub fn is_newer_function(function: FormulaFunction) -> bool {
		function == FormulaFunction::Concat
	}

	fn number(&mut self) -> Result<Parsed, FormulaError> {
		let start = self.position;
		let is_digit = |char: char| char.is_ascii_digit() || char == '.';
		self.take_while(is_digit);
		// an exponent, but never the `e` of a word
		let end = self.position;
		if matches!(self.peek(), Some('e' | 'E')) {
			self.position += 1;
			if matches!(self.peek(), Some('+' | '-')) {
				self.position += 1;
			}
			if self.take_while(|char| char.is_ascii_digit()).is_empty() {
				self.position = end;
			}
		}
		let digits = &self.source[start..self.position];
		// a leading zero says nothing in a formula, where it makes a cell a code
		let trimmed = digits.trim_start_matches('0');
		let trimmed =
			match trimmed.starts_with(|char: char| char.is_ascii_digit()) {
				true => trimmed.to_string(),
				false => format!("0{trimmed}"),
			};
		match FormulaNumber::read(&trimmed) {
			Some(number) => Self::leaf(FormulaExpr::Literal(number.into())),
			None => {
				self.position = start;
				self.error(&format!("a number, and `{digits}` is none"))
					.xmap(Err)
			}
		}
	}

	/// The text between two of `quote`, a doubled one being one of them.
	fn quoted(&mut self, quote: char) -> Result<String, FormulaError> {
		let start = self.position;
		self.position += quote.len_utf8();
		let mut text = String::new();
		while let Some(char) = self.peek() {
			self.position += char.len_utf8();
			if char != quote {
				text.push(char);
			} else if self.eat_adjacent(quote) {
				text.push(quote);
			} else {
				return text.xok();
			}
		}
		self.position = start;
		self.error(&format!("a closing `{quote}`")).xmap(Err)
	}

	/// The name between brackets, a doubled `]` being one of its own.
	fn bracketed(&mut self) -> Result<SmolStr, FormulaError> {
		let start = self.position;
		self.position += 1;
		let mut name = String::new();
		while let Some(char) = self.peek() {
			self.position += char.len_utf8();
			if char != ']' {
				name.push(char);
			} else if self.eat_adjacent(']') {
				name.push(char);
			} else if name.trim().is_empty() {
				break;
			} else {
				return SmolStr::from(name.trim()).xok();
			}
		}
		self.position = start;
		self.error("a column's name in brackets, ie `[Unit price]`")
			.xmap(Err)
	}

	fn binary(
		&self,
		operator: FormulaOperator,
		(left, left_depth): Parsed,
		(right, right_depth): Parsed,
	) -> Result<Parsed, FormulaError> {
		let expr =
			FormulaExpr::Binary(operator, Box::new(left), Box::new(right));
		self.deeper(expr, left_depth.max(right_depth))
	}

	/// `expr` one level over its deepest part, whose parts read no range.
	fn deeper(
		&self,
		expr: FormulaExpr,
		depth: usize,
	) -> Result<Parsed, FormulaError> {
		match &expr {
			FormulaExpr::Negate(inner)
			| FormulaExpr::Percent(inner)
			| FormulaExpr::Above(inner) => {
				self.refuse_ranges(core::slice::from_ref(inner))?
			}
			FormulaExpr::Binary(_, left, right) => {
				self.refuse_ranges(core::slice::from_ref(left))?;
				self.refuse_ranges(core::slice::from_ref(right))?;
			}
			_ => {}
		}
		match depth < Self::MAX_DEPTH {
			true => (expr, depth + 1).xok(),
			false => self.error("fewer steps in one formula").xmap(Err),
		}
	}

	/// Refuses a range where one value is read.
	fn refuse_ranges(&self, exprs: &[FormulaExpr]) -> Result<(), FormulaError> {
		let is_range = |expr: &FormulaExpr| {
			matches!(
				expr,
				FormulaExpr::Reference(FormulaReference {
					target: ReferenceTarget::Range(..)
						| ReferenceTarget::Columns(..),
					..
				})
			)
		};
		match exprs.iter().any(is_range) {
			true => self
				.error(
					"one value, a range being read whole by a function, ie `sum(B2:B4)`",
				)
				.xmap(Err),
			false => Ok(()),
		}
	}

	fn leaf(expr: FormulaExpr) -> Result<Parsed, FormulaError> { Ok((expr, 1)) }

	/// Runs `parse` one level further in.
	fn nested(
		&mut self,
		parse: impl FnOnce(&mut Self) -> Result<Parsed, FormulaError>,
	) -> Result<Parsed, FormulaError> {
		if self.nesting == Self::MAX_NESTING {
			return self.error("fewer brackets inside brackets").xmap(Err);
		}
		self.nesting += 1;
		let parsed = parse(self)?;
		self.nesting -= 1;
		parsed.xok()
	}

	fn is_word_start(char: char) -> bool {
		char.is_alphabetic() || matches!(char, '_' | '$')
	}

	fn take_word(&mut self) -> &'a str {
		self.take_while(|char| {
			char.is_alphanumeric() || matches!(char, '_' | '$' | '.')
		})
	}

	fn take_while(&mut self, is_taken: impl Fn(char) -> bool) -> &'a str {
		let rest = &self.source[self.position..];
		let taken = rest
			.find(|char| !is_taken(char))
			.map(|end| &rest[..end])
			.unwrap_or(rest);
		self.position += taken.len();
		taken
	}

	fn peek(&self) -> Option<char> {
		self.source[self.position..].chars().next()
	}

	fn skip_space(&mut self) { self.take_while(char::is_whitespace); }

	/// Reads `token` past any space, answering whether it was there.
	fn eat(&mut self, token: &str) -> bool {
		let start = self.position;
		self.skip_space();
		match self.source[self.position..].starts_with(token) {
			true => {
				self.position += token.len();
				true
			}
			false => {
				self.position = start;
				false
			}
		}
	}

	/// Reads `char` where it is next, with no space before it.
	/// Takes the `!` after a table's name, which `!=` is not.
	fn eat_table_mark(&mut self) -> bool {
		!self.source[self.position..].starts_with("!=")
			&& self.eat_adjacent('!')
	}

	fn eat_adjacent(&mut self, char: char) -> bool {
		let is_next = self.peek() == Some(char);
		if is_next {
			self.position += char.len_utf8();
		}
		is_next
	}

	fn expect(&mut self, token: &str) -> Result<(), FormulaError> {
		match self.eat(token) {
			true => Ok(()),
			false => self.expected(&format!("`{token}`")).xmap(Err),
		}
	}

	/// The error of `what` being expected next, saying what is there.
	fn expected(&mut self, what: &str) -> FormulaError {
		self.skip_space();
		let found = match self.peek() {
			Some(char) => format!("`{char}`"),
			None => "the end".into(),
		};
		self.error(&format!("{what}, and found {found}"))
	}

	/// The error of `what` being expected here.
	fn error(&self, what: &str) -> FormulaError {
		let place = self.source[..self.position].chars().count() + 1;
		FormulaError::new(
			FormulaErrorCode::Syntax,
			format!("character {place} expected {what}"),
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The expression written out with a bracket around every operation, so
	/// what binds to what is read off it.
	fn shape(expr: &FormulaExpr) -> String {
		let list = |args: &[FormulaExpr]| {
			args.iter().map(shape).collect::<Vec<_>>().join(", ")
		};
		match expr {
			FormulaExpr::Literal(FormulaValue::Text(text)) => {
				format!("{text:?}")
			}
			FormulaExpr::Literal(value) => value.to_string(),
			FormulaExpr::Negate(inner) => format!("(-{})", shape(inner)),
			FormulaExpr::Percent(inner) => format!("({}%)", shape(inner)),
			FormulaExpr::Above(inner) => format!("above({})", shape(inner)),
			FormulaExpr::Binary(operator, left, right) => {
				format!(
					"({} {} {})",
					shape(left),
					operator.as_str(),
					shape(right)
				)
			}
			FormulaExpr::Call(function, args) => {
				format!("{}({})", function.name(), list(args))
			}
			FormulaExpr::Reference(FormulaReference { table, target }) => {
				let table = table
					.as_ref()
					.map(|table| format!("{table}!"))
					.unwrap_or_default();
				let target = match target {
					ReferenceTarget::Column(name) => format!("[{name}]"),
					ReferenceTarget::Lookup(name, key) => {
						format!("[{name}][{}]", shape(key))
					}
					ReferenceTarget::Slot(slot) => slot.to_string(),
					ReferenceTarget::Range(first, last) => {
						format!("{first}:{last}")
					}
					ReferenceTarget::Columns(first, last) => {
						format!("{first}:{last}")
					}
				};
				format!("{table}{target}")
			}
		}
	}

	#[beet_core::test]
	fn parses_what_binds_to_what() {
		for (source, expected) in [
			("=Price * Qty", "([Price] * [Qty])"),
			("1 + 2 * 3 - 4", "((1 + (2 * 3)) - 4)"),
			("(1 + 2) * 3", "((1 + 2) * 3)"),
			("10% * 2^3", "((10%) * (2 ^ 3))"),
			("2^-1", "(2 ^ (-1))"),
			("-Price + 1", "((-[Price]) + 1)"),
			("a & \"b \"\"c\"\"\" = d", "(([a] & \"b \\\"c\\\"\") = [d])"),
			("Price != 3", "([Price] <> 3)"),
			("Price!=3", "([Price] <> 3)"),
			("[Any name]!=3", "([Any name] <> 3)"),
			("Price == 3", "([Price] = 3)"),
			("[Unit price]*Qty", "([Unit price] * [Qty])"),
			("[a]]b]", "[a]b]"),
			("Cost[\"Tax\"]", "[Cost][\"Tax\"]"),
			("Rates!Rate[Currency]", "Rates![Rate][[Currency]]"),
			("'Q1 Sales'!B2", "Q1 Sales!B2"),
			("[Q1 Sales]!Cost", "Q1 Sales![Cost]"),
			("SUM(b2:$B$4, D:D)", "sum(B2:$B$4, D:D)"),
			(
				"sum(if(Region = \"North\", Cost))",
				"sum(if(([Region] = \"North\"), [Cost]))",
			),
			("above(Balance) + 1.50", "(above([Balance]) + 1.5)"),
			("Q1", "Q1"),
			("[Q1]", "[Q1]"),
			("true", "true"),
			("007 + 0.5", "(7 + 0.5)"),
			("1e3+2", "(1000 + 2)"),
			("größe * 2", "([größe] * 2)"),
			// three letters and digits are a slot, whatever they spell
			("LOG10", "LOG10"),
		] {
			FormulaExpr::parse(source)
				.map(|expr| shape(&expr))
				.xpect_eq(Ok(expected.to_string()));
		}
	}

	#[beet_core::test]
	fn says_where_and_what_was_expected() {
		for (source, code, reason) in [
			("=", "#ERROR!", "character 2 expected a value"),
			("=Price *", "#ERROR!", "character 9 expected a value"),
			("Unit price", "#ERROR!", "`[Unit price]`, and found `p`"),
			("5 % 3", "#ERROR!", "a remainder is `mod(5, 3)`"),
			("-2^2", "#ERROR!", "`(-2)^2` or `-(2^2)`"),
			("2^3^2", "#ERROR!", "`(2^3)^2` or `2^(3^2)`"),
			("1 < 2 < 3", "#ERROR!", "and(a < b, b < c)"),
			("(1 + 2", "#ERROR!", "expected `)`, and found the end"),
			("sum(1 2)", "#ERROR!", "expected `,` or `)`, and found `2`"),
			("\"open", "#ERROR!", "a closing `\"`"),
			(
				"round(1)",
				"#ERROR!",
				"2 values in `round(..)`, which has 1",
			),
			("left()", "#ERROR!", "1 to 2 values in `left(..)`"),
			("B2:B4 * 2", "#ERROR!", "read whole by a function"),
			("abs(B2:B4)", "#ERROR!", "read whole by a function"),
			("B2:B4", "#ERROR!", "read whole by a function"),
			("Cost[B:B]", "#ERROR!", "read whole by a function"),
			("sum(B2:B4 * 2)", "#ERROR!", "read whole by a function"),
			(
				"frobnicate(1)",
				"#NAME?",
				"no function is called `frobnicate`",
			),
			("[]", "#ERROR!", "a column's name in brackets"),
			("1.2.3", "#ERROR!", "`1.2.3` is none"),
			("$B", "#ERROR!", "a slot after the `$`"),
			("B2:", "#ERROR!", "the range's last slot"),
		] {
			let error = FormulaExpr::parse(source).unwrap_err();
			error.code().as_str().xpect_eq(code);
			error.to_string().xpect_contains(reason);
		}
	}

	/// However long or deep, a formula is parsed or refused and never
	/// overflows.
	#[beet_core::test]
	fn refuses_endless_formulas() {
		for source in [
			"(".repeat(100_000),
			"-".repeat(100_000),
			"1+".repeat(100_000) + "1",
			format!("1{}", "%".repeat(100_000)),
			"abs(".repeat(100_000),
		] {
			FormulaExpr::parse(&source)
				.unwrap_err()
				.to_string()
				.xpect_contains("fewer");
		}
		FormulaExpr::parse(&("1+".repeat(200) + "1")).unwrap();
	}

	#[beet_core::test]
	fn knows_a_workbooks_own_spelling() {
		let is_portable =
			|source: &str| FormulaParser::parse(source).unwrap().1;
		for source in [
			"SUM($A$1:B2)*2",
			"IF('My Sheet'!A1<>2,\"a\",TRUE)",
			"_xlfn.CONCAT(A1,B1)",
		] {
			is_portable(source).xpect_true();
		}
		for source in [
			"sum(A1)",
			"A1==2",
			"A1!=2",
			"Price*2",
			"CONCAT(A1)",
			"ABOVE(A1)",
			"[My Sheet]!A1",
		] {
			is_portable(source).xpect_false();
		}
	}
}
