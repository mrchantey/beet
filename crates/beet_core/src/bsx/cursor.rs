//! A minimal character cursor over a `&str`, the primitive the hand-written
//! recursive-descent BSX parser is built on.
//!
//! It tracks a byte offset into the source and exposes the small peek/bump/eat
//! vocabulary the markup, value, and spread parsers share.

use super::span::SourceSpan;
use crate::prelude::*;
use core::ops::Range;

/// A forward-only character cursor over a range of a document's source, its
/// offsets counted in the whole of it.
pub(crate) struct Cursor<'a> {
	/// The full source text.
	source: &'a str,
	/// The current byte offset into [`source`](Self::source).
	offset: usize,
	/// The byte offset the range ends at.
	end: usize,
}

impl<'a> Cursor<'a> {
	/// Create a cursor over the whole of `source`.
	pub fn new(source: &'a str) -> Self {
		Self::within(source, 0..source.len())
	}

	/// Create a cursor over the `range` of `source`.
	pub fn within(source: &'a str, range: Range<usize>) -> Self {
		Self {
			source,
			offset: range.start,
			end: range.end,
		}
	}

	/// A cursor over the `range` of this one's source.
	pub fn nested(&self, range: Range<usize>) -> Self {
		Self::within(self.source, range)
	}

	/// The unconsumed remainder of the range.
	pub fn rest(&self) -> &'a str { &self.source[self.offset..self.end] }

	/// The range from `start` to here.
	pub fn span(&self, start: usize) -> SourceSpan {
		SourceSpan::new(start, self.offset)
	}

	/// `result`, its error at this offset unless it knows a nearer place.
	pub fn locate<T>(&self, result: Result<T>) -> Result<T> {
		result.map_err(|error| SourceError::located(error, self.offset))
	}

	/// The current byte offset into the source.
	pub fn offset(&self) -> usize { self.offset }

	/// Slice the source between two byte offsets recorded from [`Self::offset`].
	pub fn slice(&self, start: usize, end: usize) -> &'a str {
		&self.source[start..end]
	}

	/// Read the whole of a nested cursor by `read`, its error placed: a
	/// remainder past trailing whitespace is refused rather than dropped.
	pub fn read<T>(
		mut self,
		read: impl FnOnce(&mut Self) -> Result<T>,
	) -> Result<T> {
		let result = read(&mut self).and_then(|value| {
			self.skip_ws();
			match self.is_eof() {
				true => value.xok(),
				false => bevybail!("unexpected `{}`", self.rest()),
			}
		});
		self.locate(result)
	}

	/// Whether the cursor has reached the end of its range.
	pub fn is_eof(&self) -> bool { self.offset >= self.end }

	/// The next character without consuming it.
	pub fn peek(&self) -> Option<char> { self.rest().chars().next() }

	/// Whether the remainder starts with `prefix`.
	pub fn starts_with(&self, prefix: &str) -> bool {
		self.rest().starts_with(prefix)
	}

	/// Consume and return the next character, if any.
	pub fn bump(&mut self) -> Option<char> {
		let ch = self.peek()?;
		self.offset += ch.len_utf8();
		Some(ch)
	}

	/// Consume `prefix` if the remainder starts with it, returning whether it did.
	pub fn eat(&mut self, prefix: &str) -> bool {
		if self.starts_with(prefix) {
			self.offset += prefix.len();
			true
		} else {
			false
		}
	}

	/// Consume leading ascii whitespace.
	pub fn skip_ws(&mut self) {
		while let Some(ch) = self.peek() {
			if ch.is_whitespace() {
				self.bump();
			} else {
				break;
			}
		}
	}

	/// Consume characters while `predicate` holds, returning the consumed slice.
	pub fn take_while(
		&mut self,
		mut predicate: impl FnMut(char) -> bool,
	) -> &'a str {
		let start = self.offset;
		while let Some(ch) = self.peek() {
			if predicate(ch) {
				self.bump();
			} else {
				break;
			}
		}
		&self.source[start..self.offset]
	}

	/// Consume up to (but not including) `delimiter`, returning the consumed
	/// slice. Stops at end of input if the delimiter is never found.
	pub fn take_until(&mut self, delimiter: &str) -> &'a str {
		let start = self.offset;
		while !self.is_eof() && !self.starts_with(delimiter) {
			self.bump();
		}
		&self.source[start..self.offset]
	}

	/// Consume `open`, all up to the `close` after it and that `close`,
	/// returning what they enclose, `None` where the remainder does not start
	/// with `open`. Without a `close` that is the rest of the input, refused
	/// where `closes` is.
	///
	/// ## Errors
	/// Errors at `open` where it is never closed and `closes` says it must be.
	pub fn take_enclosed(
		&mut self,
		open: &str,
		close: &str,
		closes: bool,
	) -> Result<Option<&'a str>> {
		let start = self.offset;
		if !self.eat(open) {
			return Ok(None);
		}
		let content = self.take_until(close);
		if !self.eat(close) && closes {
			return Err(SourceError::located(
				bevyhow!("`{open}` is never closed: write its `{close}`"),
				start,
			));
		}
		Ok(Some(content))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn peek_and_bump() {
		let mut cursor = Cursor::new("ab");
		cursor.peek().unwrap().xpect_eq('a');
		cursor.bump().unwrap().xpect_eq('a');
		cursor.bump().unwrap().xpect_eq('b');
		cursor.is_eof().xpect_true();
	}

	#[crate::test]
	fn eat_and_take() {
		let mut cursor = Cursor::new("<div>hi</div>");
		cursor.eat("<").xpect_true();
		cursor.take_while(|ch| ch.is_alphanumeric()).xpect_eq("div");
		cursor.eat(">").xpect_true();
		cursor.take_until("</").xpect_eq("hi");
	}

	#[crate::test]
	fn skip_whitespace() {
		let mut cursor = Cursor::new("   x");
		cursor.skip_ws();
		cursor.peek().unwrap().xpect_eq('x');
	}
}
