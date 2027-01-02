//! Where the caret of a focused text field is.
use beet_core::prelude::*;

/// Where the caret is in the text of the [focused](super::Focus) field it is
/// on, which has it at the end until a key types or moves it, and drops it as
/// the field loses the focus.
///
/// The text may be written by anything else, ie a form cleared or a change from
/// another device: [`offset_in`](Self::offset_in) is always within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct TextCaret {
	/// The bytes before the caret, [`usize::MAX`] at the end however long the
	/// text becomes.
	offset: usize,
	/// The column a caret moved from row to row keeps to, past the end of a
	/// shorter one between.
	column: Option<u32>,
}

impl Default for TextCaret {
	fn default() -> Self { Self::END }
}

impl TextCaret {
	/// After the last letter.
	pub const END: Self = Self {
		offset: usize::MAX,
		column: None,
	};

	/// Before the letter starting `offset` bytes into `text`.
	pub fn new(text: &str, offset: usize) -> Self {
		Self {
			offset: if offset < text.len() {
				offset
			} else {
				usize::MAX
			},
			column: None,
		}
	}

	/// Keeps to `column` as it is next moved from row to row.
	#[cfg(feature = "keyboard")]
	pub(super) fn with_column(mut self, column: u32) -> Self {
		self.column = Some(column);
		self
	}

	/// The column it keeps to, if it was last moved from row to row.
	#[cfg(feature = "keyboard")]
	pub(super) fn column(&self) -> Option<u32> { self.column }

	/// The bytes of `text` before the caret, never part way through what a
	/// reader sees as one letter.
	///
	/// ```
	/// # use beet_ui::prelude::*;
	/// # use beet_core::prelude::*;
	/// let caret = TextCaret::new("peel", 2);
	/// caret.offset_in("peel").xpect_eq(2);
	/// caret.offset_in("p").xpect_eq(1);
	/// TextCaret::END.offset_in("peel").xpect_eq(4);
	/// ```
	pub fn offset_in(&self, text: &str) -> usize {
		if self.offset >= text.len() {
			return text.len();
		}
		TextLength::grapheme_indices(text)
			.map(|(start, _)| start)
			.take_while(|start| *start <= self.offset)
			.last()
			.unwrap_or_default()
	}

	/// Observer: a field losing the focus drops its caret.
	#[cfg(feature = "keyboard")]
	pub(super) fn drop_on_blur(
		ev: On<Remove<super::Focus>>,
		carets: Query<(), With<TextCaret>>,
		mut commands: Commands,
	) {
		if carets.contains(ev.entity) {
			commands.entity(ev.entity).try_remove::<Self>();
		}
	}
}
