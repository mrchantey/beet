use beet_core::prelude::*;

/// Sequential block/inline rendering state used by the [`MarkdownRenderer`].
///
/// Tracks block/inline structure, list nesting, blockquote depth, image
/// capture, and the output buffer. (The ANSI terminal renderer instead paints
/// through the [`charcell`](crate::render::charcell) layout engine.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRenderState {
	/// Output buffer.
	pub buffer: String,
	/// Elements that produce block-level output with trailing newlines.
	pub block_elements: Vec<SmolStr>,
	/// Track nested list depth for indentation.
	pub list_depth: usize,
	/// Stack tracking list item contexts for ordered list numbering.
	pub list_stack: Vec<ListContext>,
	/// Whether we are inside a `<pre>` block (suppresses formatting).
	pub in_preformatted: bool,
	/// Whether a blank line is needed before the next block element.
	pub needs_block_separator: bool,
	/// Tracks whether the last character written was a newline.
	pub trailing_newline: bool,
	/// Pending href captured from the most recent `<a>` element.
	pub pending_link_href: Option<String>,
	/// Code fence info string from `<code>` inside `<pre>`.
	pub code_fence_info: Option<String>,
	/// Nesting depth of `<blockquote>` elements.
	pub blockquote_depth: usize,
}

/// Tracks the context of a list for bullets and numbering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListContext {
	Unordered,
	Ordered(usize),
}

impl Default for TextRenderState {
	fn default() -> Self { Self::new() }
}

impl TextRenderState {
	pub fn new() -> Self {
		Self {
			buffer: String::new(),
			block_elements: html_ext::element_names(html_ext::BLOCK_ELEMENTS),
			list_depth: 0,
			list_stack: Vec::new(),
			in_preformatted: false,
			needs_block_separator: false,
			trailing_newline: true, // start of document counts as newline
			pending_link_href: None,
			code_fence_info: None,
			blockquote_depth: 0,
		}
	}

	/// Override the set of block-level elements.
	pub fn with_block_elements(
		mut self,
		elements: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.block_elements = elements.into_iter().map(Into::into).collect();
		self
	}

	pub fn is_block_element(&self, name: &str) -> bool {
		let lower = name.to_ascii_lowercase();
		self.block_elements.iter().any(|el| *el == lower)
	}

	/// Ensure the buffer ends with a newline.
	pub fn ensure_newline(&mut self) {
		if !self.trailing_newline {
			self.buffer.push('\n');
			self.trailing_newline = true;
		}
	}

	/// Emit a blank-line block separator if one is pending.
	pub fn ensure_block_separator(&mut self) {
		self.ensure_block_separator_with_prefix(None);
	}

	/// Emit a blank-line block separator, prefixing the blank line with the
	/// blockquote marker when inside a blockquote.
	///
	/// `marker` is the per-level prefix string, eg `"> "` or `"▌ "`.
	/// Pass `None` when outside a blockquote or when no prefix is needed.
	pub fn ensure_block_separator_with_prefix(&mut self, marker: Option<&str>) {
		if self.needs_block_separator && !self.buffer.is_empty() {
			self.ensure_newline();
			if !self.buffer.ends_with("\n\n") {
				if let Some(marker) =
					marker.filter(|_| self.blockquote_depth > 0)
				{
					// trim trailing spaces so blank blockquote lines are
					// eg `>\n` not `> \n`
					let prefix = self.blockquote_prefix(marker);
					self.buffer.push_str(prefix.trim_end());
					self.buffer.push('\n');
				} else {
					self.buffer.push('\n');
				}
			}
		}
		self.needs_block_separator = false;
	}

	/// Take the text written since `start`, rewinding the buffer to it.
	pub fn take_from(&mut self, start: usize) -> String {
		let text = self.buffer.split_off(start);
		self.trailing_newline =
			self.buffer.is_empty() || self.buffer.ends_with('\n');
		text
	}

	/// Write text directly to the buffer, updating newline tracking.
	pub fn push_raw(&mut self, text: &str) {
		self.buffer.push_str(text);
		if !text.is_empty() {
			self.trailing_newline = text.ends_with('\n');
		}
	}

	/// Write a single character directly to the buffer.
	pub fn push_raw_char(&mut self, ch: char) {
		self.buffer.push(ch);
		self.trailing_newline = ch == '\n';
	}

	/// Write indent spaces for nested list items, as far in as the text of
	/// each item around: one less far is of the outer list, ie a `1. ` holding
	/// a `- ` by three.
	pub fn write_list_indent(&mut self) {
		let around = self.list_stack.len().saturating_sub(1);
		let indent = self.list_stack[..around]
			.iter()
			.map(|list| match list {
				ListContext::Unordered => 2,
				// the counter is past the item it is within
				ListContext::Ordered(next) => {
					format!("{}. ", next.saturating_sub(1)).len()
				}
			})
			.sum();
		self.push_raw(&" ".repeat(indent));
	}

	/// Handle entering a `<ul>` or `<ol>` element, updating list state.
	///
	/// Returns the list context that was pushed so callers can inspect it.
	pub fn enter_ul(&mut self) {
		if self.list_depth == 0 {
			self.ensure_block_separator();
		}
		self.list_depth += 1;
		self.list_stack.push(ListContext::Unordered);
	}

	pub fn enter_ol(&mut self, start: usize) {
		if self.list_depth == 0 {
			self.ensure_block_separator();
		}
		self.list_depth += 1;
		self.list_stack.push(ListContext::Ordered(start));
	}

	pub fn leave_list(&mut self) {
		self.list_depth = self.list_depth.saturating_sub(1);
		self.list_stack.pop();
	}

	/// Returns the next list item prefix (advancing ordered counters).
	///
	/// `unordered_bullet` is the marker used for unordered list items,
	/// eg `"- "` for markdown or `"• "` for ANSI output.
	pub fn next_list_prefix(&mut self, unordered_bullet: &str) -> String {
		match self.list_stack.last_mut() {
			Some(ListContext::Unordered) => unordered_bullet.to_string(),
			Some(ListContext::Ordered(num)) => {
				let prefix = format!("{}. ", num);
				*num += 1;
				prefix
			}
			None => unordered_bullet.to_string(),
		}
	}

	/// Returns the blockquote line prefix string for the current depth.
	///
	/// `prefix` is the per-level marker, eg `"> "` or `"▌ "`.
	pub fn blockquote_prefix(&self, marker: &str) -> String {
		marker.repeat(self.blockquote_depth)
	}
}
