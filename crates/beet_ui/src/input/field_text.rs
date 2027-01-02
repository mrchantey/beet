//! The text of a focused field, and what a key does to it where its caret is.
use super::keyboard::key_control_name;
use super::keyboard::pasted_text;
use crate::prelude::*;
use crate::render::layout::TextWrap;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyboardInput;

/// What a key does in a focused text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KeyEdit {
	/// Types these characters.
	Insert(String),
	/// Pastes this text.
	Paste(String),
	/// Moves the caret.
	Move(CaretMove),
	/// Takes what is between the caret and where this would move it.
	Remove(CaretMove),
}

/// Where a key moves the caret of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaretMove {
	/// Over the letter before it, however many characters make that.
	PreviousLetter,
	/// Over the letter after it.
	NextLetter,
	/// To the start of the word before it, a word ending at a space as a
	/// shell's does.
	PreviousWord,
	/// To the start of what was typed on its line, however that wraps.
	LineStart,
	/// To the start of its row, a line as it wraps.
	RowStart,
	/// To the end of its row.
	RowEnd,
	/// To the row above, or to the start from the first.
	RowAbove,
	/// To the row below, or to the end from the last.
	RowBelow,
}

impl KeyEdit {
	/// What `key` pressed with `modifiers` does in a text field, `None` for a
	/// key that means there what it does anywhere, ie `Tab`.
	pub fn of(key: &KeyboardInput, modifiers: Modifiers) -> Option<Self> {
		use CaretMove::*;
		match &key.logical_key {
			Key::Paste => {
				return pasted_text(key).map(|text| Self::Paste(text.into()));
			}
			Key::Backspace => {
				let takes_word =
					modifiers.intersects(Modifiers::CTRL | Modifiers::ALT);
				return Some(Self::Remove(match takes_word {
					true => PreviousWord,
					false => PreviousLetter,
				}));
			}
			_ => {}
		}
		if modifiers == Modifiers::CTRL {
			match key_control_name(key).as_str() {
				"KeyU" => return Some(Self::Remove(LineStart)),
				"KeyW" => return Some(Self::Remove(PreviousWord)),
				_ => {}
			}
		}
		// a chord's character, which a window names as it does typing
		if !modifiers.types_text() {
			return None;
		}
		match &key.logical_key {
			Key::Character(text) => Self::Insert(text.to_string()),
			// some backends send space distinctly
			Key::Space => Self::Insert(" ".into()),
			Key::Delete => Self::Remove(NextLetter),
			Key::ArrowLeft => Self::Move(PreviousLetter),
			Key::ArrowRight => Self::Move(NextLetter),
			Key::ArrowUp => Self::Move(RowAbove),
			Key::ArrowDown => Self::Move(RowBelow),
			Key::Home => Self::Move(RowStart),
			Key::End => Self::Move(RowEnd),
			_ => return None,
		}
		.xmap(Some)
	}

	/// Whether it moves between the rows of a field, so means nothing in a
	/// field of one.
	pub fn needs_rows(&self) -> bool {
		matches!(self, Self::Move(CaretMove::RowAbove | CaretMove::RowBelow))
	}
}

/// The text a focused field shows, and the caret in it.
#[derive(Debug, Clone)]
pub(super) struct FieldText {
	pub text: String,
	pub caret: TextCaret,
	/// How it is set in rows.
	pub wrap: TextWrap,
	/// Whether it holds line breaks, which a paste has spaces for where it
	/// does not, so no two words run together.
	pub multiline: bool,
}

impl FieldText {
	/// Makes each of `edits` in turn, what was typed together going in
	/// together, as an emoji of several characters reads otherwise until it is
	/// whole.
	pub fn apply_all(&mut self, edits: &[KeyEdit]) {
		let mut typed = String::new();
		for edit in edits {
			if let KeyEdit::Insert(text) = edit {
				typed.push_str(text);
				continue;
			}
			self.insert(&core::mem::take(&mut typed));
			self.apply(edit);
		}
		self.insert(&typed);
	}

	/// Makes `edit` where the caret is.
	pub fn apply(&mut self, edit: &KeyEdit) {
		match edit {
			KeyEdit::Insert(text) => self.insert(text),
			KeyEdit::Paste(text) if self.multiline => self.insert(text),
			KeyEdit::Paste(text) => {
				self.insert(&text.trim_end_matches('\n').replace('\n', " "))
			}
			KeyEdit::Move(to) => self.caret = self.moved(*to),
			KeyEdit::Remove(to) => {
				let from = self.caret.offset_in(&self.text);
				let to = self.moved(*to).offset_in(&self.text);
				let start = from.min(to);
				self.text.replace_range(start..from.max(to), "");
				self.caret = TextCaret::new(&self.text, start);
			}
		}
	}

	/// The caret, if it or the text is other than `before`.
	pub fn caret_since(&self, before: &Self) -> Option<TextCaret> {
		(self.text != before.text || self.caret != before.caret)
			.then_some(self.caret)
	}

	/// Puts `text` where the caret is, which then follows it.
	fn insert(&mut self, text: &str) {
		if text.is_empty() {
			return;
		}
		let start = self.caret.offset_in(&self.text);
		self.text.insert_str(start, text);
		self.caret = TextCaret::new(&self.text, start + text.len());
	}

	/// The caret as `to` moves it.
	fn moved(&self, to: CaretMove) -> TextCaret {
		let offset = self.caret.offset_in(&self.text);
		let (before, after) = self.text.split_at(offset);
		let offset = match to {
			CaretMove::PreviousLetter => TextLength::grapheme_indices(before)
				.next_back()
				.map(|(start, _)| start)
				.unwrap_or_default(),
			CaretMove::NextLetter => TextLength::grapheme_indices(after)
				.next()
				.map(|(_, letter)| offset + letter.len())
				.unwrap_or(offset),
			CaretMove::PreviousWord => before
				.trim_end()
				.char_indices()
				.rfind(|(_, ch)| ch.is_whitespace())
				.map(|(start, ch)| start + ch.len_utf8())
				.unwrap_or_default(),
			CaretMove::LineStart => before
				.rfind('\n')
				.map(|line_break| line_break + 1)
				.unwrap_or_default(),
			CaretMove::RowStart
			| CaretMove::RowEnd
			| CaretMove::RowAbove
			| CaretMove::RowBelow => return self.moved_by_rows(offset, to),
		};
		TextCaret::new(&self.text, offset)
	}

	/// The caret `offset` bytes in as `to`, a move by the rows the text is set
	/// in, moves it.
	fn moved_by_rows(&self, offset: usize, to: CaretMove) -> TextCaret {
		let stops = self.wrap.stops(&self.text);
		let Some(from) = stops.iter().find(|stop| stop.offset == offset) else {
			return self.caret;
		};
		let on_row =
			|row: u32| stops.iter().filter(move |stop| stop.row == row);
		let last_row = stops.last().map(|stop| stop.row).unwrap_or_default();
		let row = match to {
			CaretMove::RowStart => {
				let start = on_row(from.row).next().unwrap_or(from);
				return TextCaret::new(&self.text, start.offset);
			}
			CaretMove::RowEnd => {
				let end = on_row(from.row).next_back().unwrap_or(from);
				return TextCaret::new(&self.text, end.offset);
			}
			// what shows one row has none to move between
			_ if last_row == 0 => return self.caret,
			CaretMove::RowAbove if from.row == 0 => {
				return TextCaret::new(&self.text, 0);
			}
			CaretMove::RowAbove => from.row - 1,
			_ if from.row == last_row => return TextCaret::END,
			_ => from.row + 1,
		};
		let column = self.caret.column().unwrap_or(from.column);
		on_row(row)
			.take_while(|stop| stop.column <= column)
			.last()
			.or_else(|| on_row(row).next())
			.map(|stop| {
				TextCaret::new(&self.text, stop.offset).with_column(column)
			})
			.unwrap_or(self.caret)
	}
}

#[cfg(test)]
mod test {
	use super::CaretMove::*;
	use super::*;

	/// `text` with its caret where it holds a `|`, in rows of `columns`.
	fn field(text: &str, columns: u32) -> FieldText {
		let offset = text.find('|').unwrap();
		let text = text.replace('|', "");
		FieldText {
			caret: TextCaret::new(&text, offset),
			text,
			wrap: TextWrap::new(columns),
			multiline: true,
		}
	}

	/// `text` after `edits`, a `|` where the caret then is.
	fn after(text: &str, columns: u32, edits: &[KeyEdit]) -> String {
		let mut field = field(text, columns);
		field.apply_all(edits);
		let offset = field.caret.offset_in(&field.text);
		field.text.insert(offset, '|');
		field.text
	}
	fn moved(text: &str, columns: u32, moves: &[CaretMove]) -> String {
		let moves = moves.iter().copied().map(KeyEdit::Move);
		after(text, columns, &moves.collect::<Vec<_>>())
	}
	fn removed(text: &str, to: CaretMove) -> String {
		after(text, 80, &[KeyEdit::Remove(to)])
	}

	/// What a reader sees as one letter is one step, whatever makes it.
	#[beet_core::test]
	fn steps_by_whole_letters() {
		moved("ab|", 80, &[PreviousLetter]).xpect_eq("a|b");
		moved("|ab", 80, &[PreviousLetter]).xpect_eq("|ab");
		moved("ab|", 80, &[NextLetter]).xpect_eq("ab|");
		moved("a👍🏽|b", 80, &[PreviousLetter]).xpect_eq("a|👍🏽b");
		moved("cafe\u{301}|", 80, &[PreviousLetter]).xpect_eq("caf|e\u{301}");
		moved("|👩‍🍳 cooks", 80, &[NextLetter]).xpect_eq("👩‍🍳| cooks");
	}

	#[beet_core::test]
	fn types_and_takes_where_it_is() {
		let insert = |text: &str| KeyEdit::Insert(text.into());
		after("mik|", 80, &[
			KeyEdit::Move(PreviousLetter),
			insert("l"),
			KeyEdit::Move(NextLetter),
		])
		.xpect_eq("milk|");
		removed("mil|lk", PreviousLetter).xpect_eq("mi|lk");
		removed("mil|lk", NextLetter).xpect_eq("mil|k");
		removed("milk|", NextLetter).xpect_eq("milk|");
		// what several characters make goes in whole, whatever it goes before
		after("|😀", 80, &[
			insert("👩"),
			insert("\u{200d}"),
			insert("🍳"),
		])
		.xpect_eq("👩‍🍳|😀");
		removed("👍|👍🏽!", NextLetter).xpect_eq("👍|!");
	}

	#[beet_core::test]
	fn takes_a_word_and_a_line() {
		removed("red apples | now", PreviousWord).xpect_eq("red | now");
		removed("red app|les", PreviousWord).xpect_eq("red |les");
		removed("|red", PreviousWord).xpect_eq("|red");
		removed("red app|les", LineStart).xpect_eq("|les");
		removed("one\nred app|les", LineStart).xpect_eq("one\n|les");
	}

	#[beet_core::test]
	fn moves_by_rows() {
		// "one two", "three", "four"
		let text = "one two three fo|ur";
		moved(text, 7, &[RowStart]).xpect_eq("one two three |four");
		moved(text, 7, &[RowEnd]).xpect_eq("one two three four|");
		moved(text, 7, &[RowAbove]).xpect_eq("one two th|ree four");
		moved(text, 7, &[RowAbove, RowEnd]).xpect_eq("one two three| four");
		moved(text, 7, &[RowAbove, RowAbove]).xpect_eq("on|e two three four");
		// past the first row and the last are the ends
		moved(text, 7, &[RowAbove, RowAbove, RowAbove])
			.xpect_eq("|one two three four");
		moved(text, 7, &[RowBelow]).xpect_eq("one two three four|");
		// a shorter row between leaves the column kept to
		moved("abcd|\nx\nabcdef", 9, &[RowBelow, RowBelow])
			.xpect_eq("abcd\nx\nabcd|ef");
		// one row has none to move between
		moved("o|ne", 7, &[RowAbove]).xpect_eq("o|ne");
	}
}

/// A field worked by a terminal's own bytes.
#[cfg(all(test, feature = "tui"))]
mod terminal_test {
	use crate::prelude::*;
	use crate::render::charcell::test_host::TestHost;
	use crate::style::Length;
	use crate::style::Overflow;
	use beet_core::prelude::*;
	use bevy::math::UVec2;

	/// A page of a field holding `value`, eight columns of text wide, and more
	/// rows below it than the terminal shows.
	fn page(value: &str) -> TestHost {
		let mut host = TestHost::sized(UVec2::new(20, 8));
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([
				Rule::class("page")
					.with_value(style::properties::Height, Length::Rem(8.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
				Rule::class("plain")
					.with_value(style::properties::Width, Length::Rem(9.))
					.with_value(
						style::properties::ForegroundColor,
						Color::WHITE,
					)
					.with_value(
						style::properties::BackgroundColor,
						Color::BLACK,
					),
			]);
		let rows = (0..30)
			.map(|index| rsx! { <div>{format!("row {index}")}</div> })
			.collect::<Vec<_>>();
		host.spawn_content(rsx! {
			<div class="page">
				<input class="plain" {(Value::str(value), FocusOnAdd)}/>
				{rows}
			</div>
		});
		host.step();
		host.step();
		host
	}

	fn press(host: &mut TestHost, bytes: &[u8]) {
		host.send_input(bytes);
		host.step();
		host.step();
	}

	/// The letter painted under the caret: dark on light where the rest of
	/// the field is light on dark.
	fn under_caret(host: &TestHost) -> Option<String> {
		let buffer = host
			.app
			.world()
			.get::<DoubleBuffer>(host.host)
			.unwrap()
			.front_buffer();
		let size = buffer.size();
		(0..size.y)
			.flat_map(|y| (0..size.x).map(move |x| UVec2::new(x, y)))
			.filter_map(|pos| buffer.get(pos))
			.find(|cell| cell.style.background == Some(Color::WHITE))
			.and_then(|cell| cell.symbol.clone())
			.map(|symbol| symbol.to_string())
	}

	fn scrolled(host: &mut TestHost) -> i32 {
		let world = host.app.world_mut();
		world
			.query::<&ScrollPosition>()
			.iter(world)
			.map(|scroll| scroll.offset.y)
			.max()
			.unwrap_or_default()
	}

	fn value(host: &mut TestHost) -> String {
		let world = host.app.world_mut();
		world
			.query_filtered::<&Value, With<Focus>>()
			.single(world)
			.unwrap()
			.to_string()
	}

	/// The caret paints on the letter it goes before, and past the last.
	#[beet_core::test]
	fn paints_where_it_is() {
		let mut host = page("milk");
		host.frame_plain().xpect_contains("milk▏");
		under_caret(&host).xpect_none();
		press(&mut host, b"\x1b[D");
		under_caret(&host).xpect_eq(Some("k".into()));
		host.frame_plain()
			.xpect_contains("milk")
			.xnot()
			.xpect_contains("▏");
		press(&mut host, b"\x1b[H");
		under_caret(&host).xpect_eq(Some("m".into()));
		press(&mut host, b"\x1b[F");
		host.frame_plain().xpect_contains("milk▏");
		// spaces typed together show as one, and hide no letter
		press(&mut host, b"  s\x1b[D\x1b[D");
		under_caret(&host).xpect_eq(Some("s".into()));
		host.frame_plain().xpect_contains("milk s");
	}

	/// Up and Down move between the rows of a field that wraps and scroll the
	/// page past one that does not.
	#[beet_core::test]
	fn rows_keep_the_arrows() {
		let mut host = page("one two three");
		// "one two", "three"
		press(&mut host, b"\x1b[A");
		under_caret(&host).xpect_eq(Some("w".into()));
		press(&mut host, b"\x1b[B\x1b[D");
		under_caret(&host).xpect_eq(Some("e".into()));
		press(&mut host, b"\x1b[B");
		scrolled(&mut host).xpect_eq(0);

		let mut host = page("one");
		press(&mut host, b"\x1b[B");
		scrolled(&mut host).xpect_eq(1);
		// typing on brings the field back
		for _ in 0..4 {
			press(&mut host, b"\x1b[B");
		}
		scrolled(&mut host).xpect_eq(5);
		press(&mut host, b"s");
		scrolled(&mut host).xpect_eq(0);
	}

	/// What a shell's user presses to take a word and a line.
	#[beet_core::test]
	fn takes_a_word_and_a_line() {
		let mut host = page("red green blue");
		press(&mut host, b"\x17");
		value(&mut host).xpect_eq("red green ");
		press(&mut host, b"\x08");
		value(&mut host).xpect_eq("red ");
		press(&mut host, b"\x1b[D\x1b[D\x15");
		value(&mut host).xpect_eq("d ");
		press(&mut host, b"\x1b[3~");
		value(&mut host).xpect_eq(" ");
	}
}
