//! A Git merge nobody settled, left in a text: [`UnsettledMerge`].
use crate::prelude::*;
use thiserror::Error;

/// The refusal of a text holding the marks Git leaves around what two sides of a
/// merge each changed, `<<<<<<<`, `=======` and `>>>>>>>` at the start of a
/// line: whatever else reads wrong there, this is what whoever wrote it mends.
///
/// One half settled, its first mark taken out and its last left, is one too.
///
/// ## Example
/// ```rust
/// # use beet_core::prelude::*;
/// let text = "Sow in\n<<<<<<< HEAD\nspring\n=======\nautumn\n>>>>>>> robin\n";
/// UnsettledMerge::find(text, &MediaType::Markdown).xpect_eq(Some(7));
/// UnsettledMerge::find("Sow in\nspring\n", &MediaType::Markdown).xpect_none();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
	"a Git merge starts here that nobody settled: keep what it should say of its \
	 two sides, and take out its `<<<<<<<`, `=======` and `>>>>>>>` lines"
)]
pub struct UnsettledMerge;

impl UnsettledMerge {
	/// Where the first one in `text` starts, past any shown as a sample of
	/// `media_type`: in a fence of markdown, in a `<pre>` of markup.
	pub fn find(text: &str, media_type: &MediaType) -> Option<usize> {
		if !text.contains("<<<<<<<") && !text.contains(">>>>>>>") {
			return None;
		}
		let is_markdown =
			matches!(media_type, MediaType::Markdown | MediaType::Mdx);
		let is_markup = is_markdown
			|| matches!(
				media_type,
				MediaType::Html | MediaType::Xml | MediaType::Bsx
			);
		let mut fence = None::<&str>;
		let mut in_pre = false;
		// where the sides were parted, for one whose first mark is taken out
		let mut parted = None;
		let mut offset = 0;
		for written in text.split_inclusive('\n') {
			let start = offset;
			offset += written.len();
			let line = written.trim_end();
			if is_markdown && !in_pre {
				match (fence, Self::fence(line)) {
					(None, Some(opened)) => {
						fence = Some(opened);
						continue;
					}
					(Some(opened), Some(closed))
						if closed.starts_with(opened)
							&& line.trim_start() == closed =>
					{
						fence = None;
						continue;
					}
					(Some(_), _) => continue,
					(None, None) => {}
				}
			}
			if is_markup {
				let opened = line.rfind("<pre");
				let closed = line.rfind("</pre");
				in_pre = match (opened, closed) {
					(None, None) => in_pre,
					(opened, closed) => opened > closed,
				};
				if in_pre {
					continue;
				}
			}
			if Self::is_mark(line, "<<<<<<<") {
				return Some(start);
			}
			if line == "=======" {
				parted.get_or_insert(start);
			}
			if Self::is_mark(line, ">>>>>>>") && parted.is_some() {
				return parted;
			}
		}
		None
	}

	/// Whether `line` is the `mark` Git writes, alone or before the name of its
	/// side.
	fn is_mark(line: &str, mark: &str) -> bool {
		line.strip_prefix(mark)
			.is_some_and(|name| name.is_empty() || name.starts_with(' '))
	}

	/// The run of backticks or tildes opening or closing a fence on `line`.
	fn fence(line: &str) -> Option<&str> {
		let line = line.trim_start();
		['`', '~'].into_iter().find_map(|char| {
			let info = line.trim_start_matches(char);
			let run = &line[..line.len() - info.len()];
			// a code span opening a line is no fence
			(run.len() >= 3 && !(char == '`' && info.contains('`')))
				.then_some(run)
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The line of `text` its first unsettled merge starts on.
	fn line(text: &str, media_type: MediaType) -> Option<usize> {
		UnsettledMerge::find(text, &media_type)
			.map(|offset| text[..offset].matches('\n').count() + 1)
	}

	#[crate::test]
	fn finds_where_it_starts() {
		let merge = "a\n<<<<<<< HEAD\nb\n||||||| base\nc\n=======\nd\n>>>>>>> robin/shelf\n";
		for media_type in [MediaType::Markdown, MediaType::Json, MediaType::Bsx]
		{
			line(merge, media_type).xpect_eq(Some(2));
		}
		line(&merge.replace('\n', "\r\n"), MediaType::Markdown)
			.xpect_eq(Some(2));
		// half settled, either end of it left
		line("a\n<<<<<<< HEAD\nb\n", MediaType::Markdown).xpect_eq(Some(2));
		line("a\nb\n=======\nc\n>>>>>>> robin\n", MediaType::Markdown)
			.xpect_eq(Some(3));
	}

	/// What reads alike and is none: a heading underlined, a quote within
	/// quotes, a mark within a line.
	#[crate::test]
	fn passes_what_reads_alike() {
		for text in [
			"Title\n=======\n\n> said\n",
			">>>>>>> deep in an old letter\n",
			"see `<<<<<<< HEAD` there\n",
			"<<<<<<<<< nine\n",
		] {
			line(text, MediaType::Markdown).xpect_none();
		}
	}

	/// A document about Git shows the marks in a block of code.
	#[crate::test]
	fn passes_a_sample() {
		let merge = "<<<<<<< HEAD\nb\n=======\nd\n>>>>>>> robin\n";
		for fence in ["```", "~~~~", "```diff"] {
			let close = fence.trim_end_matches("diff");
			let text = format!("Git writes\n\n{fence}\n{merge}{close}\n\nso\n");
			line(&text, MediaType::Markdown).xpect_none();
			// and one below it is still found
			line(&format!("{text}{merge}"), MediaType::Markdown)
				.xpect_eq(Some(12));
		}
		// a fence within a longer one closes nothing
		line(
			&format!("````\n```\n{merge}```\n````\n"),
			MediaType::Markdown,
		)
		.xpect_none();
		// a code span is no fence
		line(&format!("```a```\n{merge}"), MediaType::Markdown)
			.xpect_eq(Some(2));
		let pre = format!("<p>so</p>\n<pre>\n{merge}</pre>\n");
		line(&pre, MediaType::Html).xpect_none();
		line(&format!("{pre}{merge}"), MediaType::Html).xpect_eq(Some(9));
	}
}
