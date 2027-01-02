//! [`MergeMarks`]: a merge Git left for a person to settle.
use crate::prelude::*;

/// The marks Git writes into a file two people changed alike, ours above a
/// `=======` and theirs beneath it, which whoever merges is to settle.
///
/// A document holding them is refused by [`refuse`](Self::refuse) before any
/// reader of its format meets one, each calling it a mistake of its own.
pub struct MergeMarks;

impl MergeMarks {
	const ABOVE: &str = "<<<<<<<";
	const BETWEEN: &str = "=======";
	const BENEATH: &str = ">>>>>>>";

	/// Refuse `bytes` where they hold an unsettled merge, and where it starts.
	///
	/// ## Errors
	/// A [`SourceError`] at the first mark, unless it is in a markdown
	/// document's block of code, which shows marks rather than holding them.
	pub fn refuse(bytes: &MediaBytes) -> Result {
		match Self::find(bytes) {
			Some(offset) => Err(SourceError::located(
				bevyhow!(
					"a merge is not settled here: keep the lines that are \
					 wanted and remove the marks Git left, `{}`, `{}` and `{}`",
					Self::ABOVE,
					Self::BETWEEN,
					Self::BENEATH
				),
				offset,
			)),
			None => OK,
		}
	}

	/// Where the first mark of an unsettled merge in `bytes` starts. The mark
	/// between two sides is a heading's underline too, so it is one only where
	/// the mark beneath them follows.
	fn find(bytes: &MediaBytes) -> Option<usize> {
		let text = core::str::from_utf8(bytes).ok()?;
		// most documents hold none, and no line of theirs is read
		if !text.contains(Self::ABOVE) && !text.contains(Self::BENEATH) {
			return None;
		}
		let fences_code =
			matches!(bytes.media_type(), MediaType::Markdown | MediaType::Mdx);
		let mut code = None;
		let mut between = None;
		let mut offset = 0;
		for line in text.split_inclusive('\n') {
			let start = offset;
			offset += line.len();
			let line = line.trim_end_matches(['\r', '\n']);
			if fences_code && let Some(fence) = CodeFence::parse(line) {
				match &code {
					None => code = Some(fence),
					Some(open) if fence.closes(open) => code = None,
					Some(_) => {}
				}
			} else if code.is_some() {
			} else if Self::is_mark(line, Self::ABOVE) {
				return Some(start);
			} else if line == Self::BETWEEN {
				between.get_or_insert(start);
			} else if Self::is_mark(line, Self::BENEATH) && between.is_some() {
				return between;
			}
		}
		None
	}

	/// Whether `line` is `mark`, alone or before the name of its side.
	fn is_mark(line: &str, mark: &str) -> bool {
		line.strip_prefix(mark)
			.is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
	}
}

/// A line opening or closing a markdown block of code.
struct CodeFence {
	character: char,
	length: usize,
	/// Whether anything follows it, ie a language, which no closing one has.
	is_named: bool,
}

impl CodeFence {
	fn parse(line: &str) -> Option<Self> {
		let fence = line.trim_start_matches(' ');
		let character =
			fence.chars().next().filter(|char| "`~".contains(*char))?;
		let named = fence.trim_start_matches(character);
		let length = fence.len() - named.len();
		// one indented further is code already, and a backtick after the
		// fence makes it code within a line
		(line.len() - fence.len() < 4
			&& length >= 3
			&& !(character == '`' && named.contains('`')))
		.then(|| Self {
			character,
			length,
			is_named: !named.trim().is_empty(),
		})
	}

	fn closes(&self, open: &Self) -> bool {
		self.character == open.character
			&& self.length >= open.length
			&& !self.is_named
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Where a markdown document of `text` is refused.
	fn refused_at(text: &str) -> Option<u32> {
		MergeMarks::refuse(&MediaBytes::new_str(MediaType::Markdown, text))
			.err()
			.and_then(|error| SourceError::split(error).0)
	}

	#[crate::test]
	fn a_merge_is_found_where_it_starts() {
		refused_at("# Kiln\n\n<<<<<<< HEAD\nfour\n=======\nfive\n>>>>>>> sam\n")
			.xpect_eq(Some(8));
		refused_at("a\r\n<<<<<<< HEAD\r\nfour\r\n").xpect_eq(Some(3));
		// the mark above taken out, and the rest forgotten
		refused_at("four\n=======\nfive\n>>>>>>> sam\n").xpect_eq(Some(5));
	}

	#[crate::test]
	fn what_only_looks_like_one_is_left_alone() {
		refused_at("Heading\n=======\n\n> quoted\n").xpect_none();
		refused_at("a\n\n>>>>>>> quoted seven deep\n").xpect_none();
		refused_at("<<<<<<<< eight\n    <<<<<<< HEAD\n").xpect_none();
	}

	/// A document about Git shows the marks in its code.
	#[crate::test]
	fn a_block_of_code_shows_them() {
		let marks = "<<<<<<< HEAD\nfour\n=======\nfive\n>>>>>>> sam\n";
		refused_at(&format!("```diff\n{marks}```\n")).xpect_none();
		refused_at(&format!("~~~~\n~~~\n{marks}~~~~\n")).xpect_none();
		// while one after the code is a merge
		refused_at(&format!("```\na\n```\n{marks}")).xpect_eq(Some(10));
		// and no other format has such a block
		MergeMarks::refuse(&MediaBytes::new_str(
			MediaType::Bsx,
			&format!("```\n{marks}```\n"),
		))
		.xpect_err();
	}
}
