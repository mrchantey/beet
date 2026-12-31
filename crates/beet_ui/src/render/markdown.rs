use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;

/// The markdown target's own render params, which every scene route takes
/// through its render params.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub struct MarkdownParams {
	/// Lead a markdown render with the frontmatter its root's metadata
	/// declares, its author and dates among it, in the format named,
	/// `--frontmatter=toml` or `--frontmatter=yaml`.
	pub frontmatter: Option<MediaType>,
	/// Write what the page hides rather than skip it, `--hidden`, so a
	/// document dumps whole, ie a deck's hidden slides as card articles
	/// carrying `hidden`.
	pub hidden: bool,
}

/// Renders an entity tree back to a markdown string via [`NodeVisitor`].
///
/// Converts HTML-like element trees (as produced by [`MarkdownParser`])
/// back into CommonMark-compatible markdown. Supports headings, emphasis,
/// strong, links, images, lists, task list checkboxes, code blocks,
/// blockquotes, thematic breaks, inline code and GFM tables with their captions.
/// A `<mark>`, and a `<span>` carrying a
/// `style`, pass through as inline HTML, since markdown has no syntax for what
/// they signal. Asked for frontmatter, `--frontmatter=toml` or `=yaml`
/// ([`MarkdownParams`]), a render leads with the block declaring its root's
/// frontmatter components ([`FrontmatterBlock::write`]), so a parsed markdown file
/// renders its metadata back and a Word file its core properties.
///
/// An `article` carrying a `data-` attribute, ie a deck's `article
/// data-card` or a workbook's `article data-worksheet`, writes as markdown
/// authors one, an HTML block of its open tag with every attribute, its
/// markdown and its close tag, each a block of its own, since those
/// attributes say what it is and markdown has no syntax for them. Any other
/// `article` writes as its content.
///
/// A `hidden` element writes nothing, as the web and the terminal show
/// nothing of it, unless asked for with `--hidden` ([`MarkdownParams`]) or
/// [`with_hidden`](Self::with_hidden), when it writes as any other does, an
/// article keeping its `hidden` among its attributes.
///
/// A [`Comment`] is an authoring note, never a page's content, so it is
/// skipped unless [`with_comments`](Self::with_comments) keeps it, as a writer
/// round-tripping a source must.
///
/// A tag carrying no text ([`RenderTreeQuery::is_textless`]) is skipped,
/// unless the [`HtmlPassthrough`] names it, by default the embedded ones
/// (`video`, `iframe`, `svg`, ..): that element and everything inside it is
/// written whole as raw HTML through an [`HtmlRenderer`], a block of its own
/// between blocks and inline among words. One saying it is decoration, ie an
/// icon with `aria-hidden="true"`, is skipped as a `hidden` element is.
///
/// A tree read from a richer format reads as a person would write it: an
/// inline wrapper's edge whitespace sits outside its marker, two adjacent
/// wrappers of one look read as one, an empty wrapper or block writes
/// nothing, and a table nested in a cell, which GFM cannot hold, follows its
/// host, named in the cell.
#[derive(Debug, Clone, PartialEq, Eq, SetWith)]
#[set_with(skip)]
pub struct MarkdownRenderer {
	/// The textless tags written as raw HTML rather than skipped.
	#[set_with]
	html_passthrough: HtmlPassthrough,
	/// Shared block/inline tracking state and output buffer.
	state: TextRenderState,
	/// Skip [`Comment`] nodes, the default.
	strip_comments: bool,
	/// The inline elements open in the walk, innermost last, each with the
	/// markers it writes.
	inline_stack: Vec<InlineMark>,
	/// Inline wrappers opened but not yet written: written before the first
	/// words inside them, after their leading whitespace, and dropped when
	/// nothing is.
	pending_opens: Vec<InlineMark>,
	/// Inline wrappers closed but not yet written: written before whatever
	/// follows, after hoisting the trailing whitespace, and cancelled when
	/// the same wrapper opens again at once.
	pending_closes: Vec<InlineMark>,
	/// The blocks open in the walk, innermost last, so an empty one is
	/// unwritten.
	blocks: Vec<BlockStart>,
	/// The tables being collected, innermost last.
	tables: Vec<TableCapture>,
	/// The passthrough element open in the walk, written by its own
	/// [`HtmlRenderer`] until it closes.
	passthrough: Option<Passthrough>,
	/// The articles open in the walk written as HTML blocks, innermost last.
	html_blocks: Vec<Entity>,
	/// Write hidden elements rather than skip them.
	write_hidden: bool,
	/// A checkbox was just written, so the words after it are spaced from
	/// it unless they bring their own space.
	after_box: bool,
	/// The element that just ended with nothing written after it, if any:
	/// `Some(true)` for an [item](Self::is_item), so an element beside it is
	/// spaced from it.
	after_element: Option<bool>,
	/// A block's prefix was just written, so the words after it lose their
	/// leading whitespace.
	at_block_start: bool,
}

/// The textless tags ([`RenderTreeQuery::is_textless`]) a [`MarkdownRenderer`]
/// writes as raw HTML instead of skipping, set on the renderer a plugin
/// installs:
/// `app.install(MarkdownRenderer::default().with_html_passthrough(HtmlPassthrough::All))`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum HtmlPassthrough {
	/// None, the words alone.
	Text,
	/// The embedded tags ([`RenderTreeQuery::EMBEDDED_TAGS`]), ie a post's
	/// `<video>` or a YouTube `<iframe>`, which markdown has no syntax for.
	#[default]
	Embedded,
	/// The embedded tags and the metadata tags
	/// ([`RenderTreeQuery::METADATA_TAGS`]), ie a `<style>` or a `<script>`.
	/// A whole page render (no `--root`) writes the layout's `<head>` too.
	All,
}

impl HtmlPassthrough {
	/// Whether a markdown render writes `tag` as raw HTML.
	pub fn passes(&self, tag: &str) -> bool {
		match self {
			Self::Text => false,
			Self::Embedded => RenderTreeQuery::EMBEDDED_TAGS.contains(&tag),
			Self::All => RenderTreeQuery::is_textless(tag),
		}
	}
}

/// A passthrough element being written as raw HTML, or walked past.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Passthrough {
	/// The element, whose leave ends the passthrough.
	root: Entity,
	/// Every visit from entering the element until leaving it.
	html: HtmlRenderer,
	/// Whether it is decoration, written nowhere.
	decoration: bool,
	/// Whether it is a block of its own rather than inline among words.
	block: bool,
}

/// An inline element's markers, ie `**` and `**` for `<strong>`; a wrapper
/// that signals nothing, ie an unstyled `<span>`, writes none.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineMark {
	wrapper: InlineWrapper,
	open: String,
	close: String,
}

impl InlineMark {
	fn new(
		wrapper: InlineWrapper,
		open: impl Into<String>,
		close: impl Into<String>,
	) -> Self {
		Self {
			wrapper,
			open: open.into(),
			close: close.into(),
		}
	}

	/// A wrapper written by its own handling, not deferred.
	fn eager(wrapper: InlineWrapper) -> Self { Self::new(wrapper, "", "") }

	fn is_deferred(&self) -> bool { !self.open.is_empty() }
}

/// Where a block began, to unwrite it when it holds nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BlockStart {
	/// The buffer before its separator.
	start: usize,
	/// The buffer after its prefix, ie `## `.
	content: usize,
	/// Whether a separator was pending before it.
	needed_separator: bool,
	/// Whether the buffer ended a line before it.
	trailing_newline: bool,
}

/// A table being collected, written as GFM when it closes, since a row is
/// only known once every cell in it is.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct TableCapture {
	/// Where the table starts in the buffer.
	start: usize,
	/// The rows so far, each cell's text.
	rows: Vec<Vec<String>>,
	/// Where the open cell's text starts in the buffer, and its column span.
	cell: Option<(usize, usize)>,
	/// Where the open caption starts in the buffer.
	caption_start: Option<usize>,
	/// The caption, written before the table.
	caption: String,
	/// The tables nested in this one's cells, written after it.
	nested: Vec<String>,
}

impl TableCapture {
	/// A cell's rendered text as one GFM cell: its lines joined by `<br>`,
	/// its pipes escaped, and an `=` leading words that would read back as a
	/// formula.
	fn cell_text(text: &str) -> String {
		let text = text
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
			.collect::<Vec<_>>()
			.join("<br>")
			.replace('|', "\\|");
		match html_ext::is_formula(&text) {
			true => format!("\\{text}"),
			false => text,
		}
	}

	/// The table as GFM, its first row the header, every row padded to the
	/// widest, its caption before it and its nested tables after.
	fn to_markdown(&self) -> String {
		let width = self.rows.iter().map(Vec::len).max().unwrap_or(0);
		let mut out = String::new();
		if !self.caption.is_empty() {
			out.push_str(&self.caption);
			out.push_str("\n\n");
		}
		if width > 0 {
			let line = |row: &Vec<String>| {
				let cells = (0..width)
					.map(|index| {
						row.get(index).map(String::as_str).unwrap_or_default()
					})
					.collect::<Vec<_>>();
				format!("| {} |\n", cells.join(" | "))
			};
			out.push_str(&line(&self.rows[0]));
			out.push_str(&format!("|{}\n", "---|".repeat(width)));
			for row in &self.rows[1..] {
				out.push_str(&line(row));
			}
		}
		for nested in &self.nested {
			out.push('\n');
			out.push_str(nested);
		}
		out
	}

	/// What a cell holding this table shows in its place: its caption's
	/// words, a comment's without its markers, ie `[table t5]`.
	fn placeholder(&self) -> String {
		let named = self
			.caption
			.trim()
			.trim_start_matches("<!--")
			.trim_end_matches("-->")
			.trim();
		match named.is_empty() {
			true => "[table]".into(),
			false => format!("[table {named}]"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineWrapper {
	Em,
	Strong,
	Del,
	InlineCode,
	/// Link wrapper deferred until leave.
	Link,
	/// Superscript.
	Sup,
	/// Subscript.
	Sub,
	/// Inline HTML, ie `<mark>`.
	Html,
	/// An element that writes nothing, ie an unstyled `<span>`.
	Transparent,
}

impl InlineWrapper {
	/// The wrapper an inline formatting element opens, `None` for any other
	/// tag. A `<span>` opens [`Self::Html`], or [`Self::Transparent`] when
	/// [`MarkdownRenderer::open_html`] finds it unstyled.
	fn of(tag: &str) -> Option<Self> {
		match tag {
			tag if DocumentText::is_italic(tag) => Some(Self::Em),
			tag if DocumentText::is_bold(tag) => Some(Self::Strong),
			"del" | "s" => Some(Self::Del),
			"sup" => Some(Self::Sup),
			"sub" => Some(Self::Sub),
			"mark" | "span" => Some(Self::Html),
			_ => None,
		}
	}

	/// The markdown delimiter written either side of its words, `None` for
	/// a wrapper written another way.
	fn delimiter(self) -> Option<&'static str> {
		match self {
			Self::Em => Some("*"),
			Self::Strong => Some("**"),
			Self::Del => Some("~~"),
			Self::Sup => Some("^"),
			Self::Sub => Some("~"),
			_ => None,
		}
	}
}

impl Default for MarkdownRenderer {
	fn default() -> Self { Self::new() }
}

impl MarkdownRenderer {
	/// The blocks unwritten when they hold nothing.
	const SUPPRESSIBLE: &[&str] =
		&["p", "h1", "h2", "h3", "h4", "h5", "h6", "li"];

	pub fn new() -> Self {
		Self {
			html_passthrough: HtmlPassthrough::default(),
			state: TextRenderState::new(),
			strip_comments: true,
			inline_stack: Vec::new(),
			pending_opens: Vec::new(),
			pending_closes: Vec::new(),
			blocks: Vec::new(),
			tables: Vec::new(),
			passthrough: None,
			html_blocks: Vec::new(),
			write_hidden: false,
			after_box: false,
			after_element: None,
			at_block_start: false,
		}
	}

	/// Keep [`Comment`] nodes (`<!-- note -->`) rather than skipping them, for
	/// a writer round-tripping a source rather than rendering a page.
	pub fn with_comments(mut self) -> Self {
		self.strip_comments = false;
		self
	}

	/// Write hidden elements rather than skip them, for a dump of a whole
	/// document rather than a render of its page.
	pub fn with_hidden(mut self) -> Self {
		self.write_hidden = true;
		self
	}

	/// Override the set of block-level elements.
	pub fn with_block_elements(
		mut self,
		elements: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.state = self.state.with_block_elements(elements);
		self
	}

	/// Consume the renderer and return the accumulated markdown string.
	pub fn into_string(self) -> String { self.state.buffer }

	/// Borrow the accumulated markdown string.
	pub fn as_str(&self) -> &str { &self.state.buffer }

	fn push_str(&mut self, text: &str) { self.state.push_raw(text); }

	fn push_char(&mut self, ch: char) { self.state.push_raw_char(ch); }

	/// Whether `tag` is a discrete item rather than a formatting run: a link,
	/// an image or a control, spaced from an element directly beside it.
	/// The punctuation that closes onto the word before it, which a space
	/// beside an item never comes between.
	const CLOSING_PUNCTUATION: [char; 8] =
		['.', ',', ';', ':', '!', '?', ')', ']'];

	fn is_item(tag: &str) -> bool {
		matches!(
			tag,
			"a" | "button" | "img" | "input" | "select" | "textarea"
		)
	}

	/// Whether `tag` may be spaced from an item directly beside it: flowing
	/// elements may, while a block, a line break and a table's structure
	/// separate themselves.
	fn spaces_from_sibling(state: &TextRenderState, tag: &str) -> bool {
		!state.is_block_element(tag)
			&& !matches!(
				tag,
				"br" | "tr"
					| "th" | "td" | "thead"
					| "tbody" | "tfoot"
					| "caption"
			)
	}

	/// Opens an inline wrapper, deferred until words are written inside it,
	/// or continuing the identical wrapper that just closed.
	fn open_inline(&mut self, mark: InlineMark) {
		if self.pending_closes.last() == Some(&mark) {
			self.pending_closes.pop();
			self.inline_stack.push(mark);
			return;
		}
		self.flush_closes();
		self.pending_opens.push(mark.clone());
		self.inline_stack.push(mark);
	}

	/// Closes the innermost inline element: an unwritten one vanishes, a
	/// written one closes once whatever follows is known.
	fn close_inline(&mut self, wrapper: InlineWrapper) -> Option<InlineMark> {
		let position = self
			.inline_stack
			.iter()
			.rposition(|mark| mark.wrapper == wrapper)?;
		let mark = self.inline_stack.remove(position);
		if !mark.is_deferred() {
			return Some(mark);
		}
		match self.pending_opens.last() == Some(&mark) {
			true => {
				self.pending_opens.pop();
			}
			false => self.pending_closes.push(mark.clone()),
		}
		Some(mark)
	}

	/// Writes the closes pending, each wrapper's trailing whitespace moved
	/// after its marker, so `**Date **` reads `**Date** `.
	fn flush_closes(&mut self) {
		for mark in core::mem::take(&mut self.pending_closes) {
			let buffer = &self.state.buffer;
			let kept = buffer.trim_end_matches([' ', '\t', '\u{a0}']).len();
			let trailing = self.state.buffer.split_off(kept);
			self.push_str(&mark.close);
			self.push_str(&trailing);
		}
	}

	/// Writes every pending marker before something that is no words, ie a
	/// line break, an image or a block.
	fn flush_inline(&mut self) {
		self.after_box = false;
		self.at_block_start = false;
		self.flush_closes();
		for mark in core::mem::take(&mut self.pending_opens) {
			self.push_str(&mark.open);
		}
	}

	/// Writes words, the pending opens after their leading whitespace and
	/// before the rest, whitespace alone leaving them pending.
	fn push_words(&mut self, text: &str) {
		let text = match self.at_block_start {
			true => text.trim_start(),
			false => text,
		};
		if text.is_empty() {
			return;
		}
		self.at_block_start = false;
		// a space beside an item waits for the words, which bring their own
		// or close the sentence it ends, ie the `.` a styled run puts after
		// a link
		if core::mem::take(&mut self.after_box)
			&& !text.starts_with(char::is_whitespace)
			&& !text.starts_with(Self::CLOSING_PUNCTUATION)
		{
			self.push_char(' ');
		}
		self.flush_closes();
		if self.pending_opens.is_empty() {
			self.push_str(text);
			return;
		}
		let rest = text.trim_start_matches([' ', '\t', '\u{a0}', '\n']);
		let lead = &text[..text.len() - rest.len()];
		self.push_str(lead);
		if rest.is_empty() {
			return;
		}
		for mark in core::mem::take(&mut self.pending_opens) {
			self.push_str(&mark.open);
		}
		self.push_str(rest);
	}

	/// Opens an inline HTML element, its `style` kept: `mark` always, any
	/// other only when styled, since an unstyled `span` signals nothing. Only
	/// the tags are HTML: CommonMark reads the words between them as markdown,
	/// so they are written as any other words are.
	fn open_html(&mut self, view: &ElementView) {
		let style = view.attribute_string("style");
		let close = format!("</{}>", view.tag());
		let open = match (view.tag(), style.is_empty()) {
			("mark", true) => "<mark>".to_string(),
			(tag, false) => {
				format!(
					"<{tag} style=\"{}\">",
					html_ext::escape_attribute(&style)
				)
			}
			_ => {
				self.inline_stack
					.push(InlineMark::eager(InlineWrapper::Transparent));
				return;
			}
		};
		self.open_inline(InlineMark::new(InlineWrapper::Html, open, close));
	}

	/// Opens a passthrough element, written whole as HTML by an embedded
	/// [`HtmlRenderer`] until it closes: a block of its own where no block or
	/// table cell holds it, else inline among the words around it.
	fn open_passthrough(&mut self, cx: &VisitContext, view: ElementView) {
		let block = self.blocks.is_empty()
			&& self.tables.last().is_none_or(|table| table.cell.is_none());
		if block {
			self.state.needs_block_separator = true;
			self.state.ensure_block_separator_with_prefix(Some("> "));
			if self.state.blockquote_depth > 0 {
				let prefix = self.state.blockquote_prefix("> ");
				self.push_str(&prefix);
			}
		}
		let mut html = match self.strip_comments {
			true => HtmlRenderer::new(),
			false => HtmlRenderer::new().with_comments(),
		};
		html.visit_element(cx, view);
		self.passthrough = Some(Passthrough {
			root: cx.entity,
			html,
			decoration: false,
			block,
		});
	}

	/// Writes the passthrough element now that it has closed.
	fn close_passthrough(&mut self) {
		let Some(passthrough) = self.passthrough.take() else {
			return;
		};
		if passthrough.decoration {
			return;
		}
		self.push_str(&passthrough.html.into_string());
		if passthrough.block {
			self.state.ensure_newline();
			self.state.needs_block_separator = true;
		}
	}

	/// Opens an `article` carrying a `data-` attribute as an HTML block, its
	/// open tag a block of its own, answering whether it did.
	fn open_html_block(
		&mut self,
		cx: &VisitContext,
		view: &ElementView,
	) -> bool {
		if view.tag() != "article"
			|| !view
				.attributes
				.iter()
				.any(|attr| attr.key().starts_with("data-"))
		{
			return false;
		}
		let mut open = String::from("<article");
		for attr in &view.attributes {
			open.push(' ');
			open.push_str(attr.key());
			// a null is a boolean attribute, present with no value
			if !attr.value.is_null() {
				open.push_str(&format!(
					"=\"{}\"",
					html_ext::escape_attribute(&attr.value.to_string())
				));
			}
		}
		open.push('>');
		self.state.ensure_block_separator();
		self.push_str(&open);
		self.state.ensure_newline();
		self.state.needs_block_separator = true;
		self.html_blocks.push(cx.entity);
		true
	}

	/// Closes the HTML block `entity` opened, if it opened one, answering
	/// whether it did.
	fn close_html_block(&mut self, entity: Entity) -> bool {
		if self.html_blocks.last() != Some(&entity) {
			return false;
		}
		self.html_blocks.pop();
		self.flush_inline();
		self.state.ensure_block_separator();
		self.push_str("</article>");
		self.state.ensure_newline();
		self.state.needs_block_separator = true;
		true
	}

	/// Records a suppressible block's start before its separator.
	fn start_block(&mut self) -> BlockStart {
		BlockStart {
			start: self.state.buffer.len(),
			content: self.state.buffer.len(),
			needed_separator: self.state.needs_block_separator,
			trailing_newline: self.state.trailing_newline,
		}
	}

	/// Closes a suppressible block, unwriting it when it wrote nothing past
	/// its prefix. Answers whether it was kept.
	fn end_block(&mut self) -> bool {
		self.flush_closes();
		let Some(block) = self.blocks.pop() else {
			return true;
		};
		// trailing spaces, or a line break, say nothing at a block's end
		let kept = self
			.state
			.buffer
			.trim_end_matches([' ', '\t', '\u{a0}', '\n'])
			.len()
			.max(block.content);
		if kept < self.state.buffer.len() {
			self.state.buffer.truncate(kept);
			self.state.trailing_newline = self.state.buffer.ends_with('\n')
				|| self.state.buffer.is_empty();
		}
		let empty = self
			.state
			.buffer
			.get(block.content..)
			.is_some_and(|written| written.trim().is_empty());
		if empty {
			self.state.buffer.truncate(block.start);
			self.state.needs_block_separator = block.needed_separator;
			self.state.trailing_newline = block.trailing_newline;
		}
		!empty
	}
}

impl NodeVisitor for MarkdownRenderer {
	/// Skips what the page hides, ie a deck's other cards and its notes,
	/// unless asked to write it, and except inside a passthrough element,
	/// written whole as HTML.
	fn skips_hidden(&self) -> bool {
		self.passthrough.is_none() && !self.write_hidden
	}

	/// Skips a textless tag the [`HtmlPassthrough`] does not name, and
	/// nothing inside a passthrough element, which is written whole.
	fn skip_node(
		&mut self,
		_cx: &VisitContext,
		(_, _, element, ..): &NodeView,
	) -> bool {
		self.passthrough.is_none()
			&& element.is_some_and(|element| {
				RenderTreeQuery::is_textless(element.tag())
					&& !self.html_passthrough.passes(element.tag())
			})
	}

	fn visit_element(&mut self, cx: &VisitContext, view: ElementView) {
		if let Some(passthrough) = &mut self.passthrough {
			passthrough.html.visit_element(cx, view);
			return;
		}
		let name = view.tag();
		if !self.write_hidden
			&& self.html_passthrough.passes(name)
			&& view.attribute_string("aria-hidden") == "true"
		{
			self.passthrough = Some(Passthrough {
				root: cx.entity,
				html: HtmlRenderer::new(),
				decoration: true,
				block: false,
			});
			return;
		}
		let value = view.value;
		let inline = InlineWrapper::of(name);
		// whether the block around has written nothing yet
		let block_start = self.at_block_start;
		let spaced = self.after_element.take().is_some_and(|after_item| {
			(after_item || Self::is_item(name))
				&& Self::spaces_from_sibling(&self.state, name)
		});
		// a line break before a block's first words writes nothing, so the
		// wrappers around it stay unwritten, ie a bold page break
		if inline.is_none() && !(name == "br" && block_start) {
			self.flush_inline();
		}
		// a block after words or an image on its line starts a line of its
		// own, ie a card's heading after its thumbnail
		if !block_start
			&& self.state.is_block_element(name)
			&& !self.state.buffer.is_empty()
			&& !self.state.buffer.ends_with('\n')
		{
			self.state.needs_block_separator = true;
		}
		// an item and an element beside it with nothing between them never
		// run together, ie a nav's links or a pair of buttons; adjacent
		// formatting runs still join, a word split across them by a richer
		// format. An inline wrapper's marker is deferred, so its space waits
		// for its words
		match (spaced, inline.is_some()) {
			(true, true) => self.after_box = true,
			(true, false)
				if !self.state.buffer.ends_with(char::is_whitespace) =>
			{
				self.push_char(' ')
			}
			_ => {}
		}
		if self.html_passthrough.passes(name) {
			self.open_passthrough(cx, view);
			return;
		}
		if self.open_html_block(cx, &view) {
			return;
		}
		let block = Self::SUPPRESSIBLE
			.contains(&name)
			.then(|| self.start_block());
		let is_checkbox = view.is_checkbox();

		match name {
			// ── Headings ──
			name if let Some(level) = DocumentText::heading_level(name) => {
				self.state.ensure_block_separator();
				let prefix = "#".repeat(level as usize);
				self.push_str(&format!("{prefix} "));
			}

			// ── Paragraph ──
			"p" => {
				self.state.ensure_block_separator_with_prefix(Some("> "));
				// emit blockquote prefix immediately so inline elements
				// (eg <em>) that open before the first text node are
				// correctly placed after the prefix
				if self.state.blockquote_depth > 0 {
					let prefix = self.state.blockquote_prefix("> ");
					self.push_str(&prefix);
				}
			}

			// ── Blockquote ──
			"blockquote" => {
				self.state.ensure_block_separator_with_prefix(Some("> "));
				self.state.blockquote_depth += 1;
			}

			// ── Lists ──
			"ul" => {
				self.state.enter_ul();
			}
			"ol" => {
				let start = view.try_as::<OrderedListView>().unwrap().start;
				self.state.enter_ol(start);
			}
			"li" => {
				self.state.ensure_newline();
				self.state.write_list_indent();
				let prefix = self.state.next_list_prefix("- ");
				self.push_str(&prefix);
				// a block opening the item belongs on its line, whatever
				// block ended in an item before it
				self.state.needs_block_separator = false;
			}

			// ── Code blocks ──
			"pre" => {
				self.state.ensure_block_separator();
				self.state.in_preformatted = true;
			}
			"code" if self.state.in_preformatted => {
				// fenced code block: the whole info string where the parser
				// kept it, else the language from the class
				let info = Some(view.attribute_string("data-info"))
					.filter(|info| !info.is_empty())
					.or_else(|| {
						view.attribute("class").and_then(|attr| {
							match attr.value {
								Value::Str(class) => class
									.strip_prefix("language-")
									.map(|lang| lang.to_string())
									.or_else(|| Some(class.to_string())),
								_ => None,
							}
						})
					})
					.unwrap_or_default();
				self.state.code_fence_info = Some(info.clone());
				self.push_str("```");
				self.push_str(&info);
				self.push_char('\n');
			}
			"code" => {
				// inline code
				self.push_char('`');
				self.inline_stack
					.push(InlineMark::eager(InlineWrapper::InlineCode));
			}

			// ── Inline formatting, and inline HTML ──
			_ if let Some(wrapper) = inline => match wrapper.delimiter() {
				Some(delimiter) => self.open_inline(InlineMark::new(
					wrapper, delimiter, delimiter,
				)),
				None => self.open_html(&view),
			},

			// ── Links ──
			"a" => {
				let href = view.attribute_string("href");
				self.state.pending_link_href = Some(href);
				self.push_char('[');
				self.inline_stack
					.push(InlineMark::eager(InlineWrapper::Link));
			}

			// ── Images (void element) ──
			"img" => {
				let src = view.attribute_string("src");
				let alt = view.attribute_string("alt");
				self.push_str(&format!("![{}]({})", alt, src));
			}

			// ── A checkbox, as a task list writes it ──
			"input" if is_checkbox => {
				self.push_str(if view.checked() { "[x]" } else { "[ ]" });
				self.after_box = true;
			}

			// ── Thematic break ──
			"hr" => {
				self.state.ensure_block_separator();
				self.push_str("---");
				self.state.ensure_newline();
				self.state.needs_block_separator = true;
			}

			// ── Line break, none before a block's first words ──
			"br" if !block_start => {
				self.push_str("  \n");
			}
			"br" => {}

			// ── Tables, collected and written on leave ──
			"table" => {
				// a table in a cell is GFM's to hold nowhere, so it follows
				// its host; any other opens a block of its own, never the
				// tail of a line of text like a list item's link
				if self.tables.last().is_none_or(|table| table.cell.is_none()) {
					self.state.needs_block_separator = true;
					self.state.ensure_block_separator();
				}
				self.tables.push(TableCapture {
					start: self.state.buffer.len(),
					..default()
				});
			}
			"caption" => {
				let start = self.state.buffer.len();
				if let Some(table) = self.tables.last_mut() {
					table.caption_start = Some(start);
				}
			}
			"tr" => {
				if let Some(table) = self.tables.last_mut() {
					table.rows.push(Vec::new());
				}
			}
			name if TableGrid::is_cell_tag(name) => {
				let span = view.colspan() as usize;
				let start = self.state.buffer.len();
				if let Some(table) = self.tables.last_mut() {
					table.cell = Some((start, span));
				}
			}
			"thead" | "tbody" | "tfoot" => {}

			// ── Catch-all for unknown block/inline elements ──
			_ => {
				if self.state.is_block_element(name) {
					self.state.ensure_block_separator();
					// leading whitespace in a block says nothing, as html
					// collapses it, ie the space after an empty first item
					self.at_block_start = true;
				}
			}
		}
		if let Some(mut block) = block {
			block.content = self.state.buffer.len();
			self.blocks.push(block);
			self.at_block_start = true;
		}
		// a control's typed value is its text, a checkbox's its box
		if let Some(value) = value
			&& !is_checkbox
		{
			self.visit_value(cx, value);
		}
	}

	fn leave_element(&mut self, cx: &VisitContext, element: &Element) {
		let name = element.tag();
		let passthrough_closed = match &mut self.passthrough {
			Some(passthrough) => {
				passthrough.html.leave_element(cx, element);
				if passthrough.root != cx.entity {
					return;
				}
				self.close_passthrough();
				true
			}
			None => false,
		};
		self.after_element = Self::spaces_from_sibling(&self.state, name)
			.then(|| Self::is_item(name));
		if passthrough_closed || self.close_html_block(cx.entity) {
			return;
		}
		if let Some(wrapper) = InlineWrapper::of(name) {
			// an unstyled span closes the transparent mark it opened
			let wrapper = match self.inline_stack.last() {
				Some(mark)
					if name == "span"
						&& mark.wrapper == InlineWrapper::Transparent =>
				{
					InlineWrapper::Transparent
				}
				_ => wrapper,
			};
			self.close_inline(wrapper);
			return;
		}
		let kept = match Self::SUPPRESSIBLE.contains(&name) {
			true => self.end_block(),
			// a void element wrote all it writes on its visit
			false if matches!(name, "input" | "img" | "br" | "hr") => true,
			false => {
				self.flush_inline();
				true
			}
		};

		match name {
			// ── Headings ──
			name if kept && DocumentText::heading_level(name).is_some() => {
				self.state.ensure_newline();
				self.state.needs_block_separator = true;
			}

			// ── Paragraph ──
			"p" if kept => {
				self.state.ensure_newline();
				self.state.needs_block_separator = true;
			}

			// ── Blockquote ──
			"blockquote" => {
				self.state.blockquote_depth =
					self.state.blockquote_depth.saturating_sub(1);
				self.state.ensure_newline();
				self.state.needs_block_separator = true;
			}

			// ── Lists ──
			"ul" | "ol" => {
				self.state.leave_list();
				if self.state.list_depth == 0 {
					self.state.ensure_newline();
				}
				// a block after a list is one of its own at any depth, ie an
				// item's paragraph after its nested list; the next item's
				// prefix clears it
				self.state.needs_block_separator = true;
			}
			"li" if kept => {
				self.state.ensure_newline();
			}

			// ── Code blocks ──
			"code" if self.state.in_preformatted => {
				self.state.ensure_newline();
				self.push_str("```");
				self.push_char('\n');
				self.state.code_fence_info = None;
			}
			"code" => {
				self.close_inline(InlineWrapper::InlineCode);
				self.push_char('`');
			}
			"pre" => {
				self.state.in_preformatted = false;
				self.state.needs_block_separator = true;
			}

			// ── Links ──
			"a" => {
				self.close_inline(InlineWrapper::Link);
				let href =
					self.state.pending_link_href.take().unwrap_or_default();
				self.push_str("](");
				self.push_str(&href);
				self.push_char(')');
			}

			// ── Tables ──
			"caption" => {
				let Some(start) = self
					.tables
					.last_mut()
					.and_then(|table| table.caption_start.take())
				else {
					return;
				};
				let caption = self.state.take_from(start).trim().to_string();
				self.state.needs_block_separator = false;
				if let Some(table) = self.tables.last_mut() {
					table.caption = caption;
				}
			}
			name if TableGrid::is_cell_tag(name) => {
				let Some((start, span)) =
					self.tables.last_mut().and_then(|table| table.cell.take())
				else {
					return;
				};
				let text =
					TableCapture::cell_text(&self.state.take_from(start));
				self.state.needs_block_separator = false;
				if let Some(table) = self.tables.last_mut() {
					if table.rows.is_empty() {
						table.rows.push(Vec::new());
					}
					let row = table.rows.last_mut().unwrap();
					row.push(text);
					row.extend((1..span).map(|_| String::new()));
				}
			}
			"table" => {
				let Some(table) = self.tables.pop() else {
					return;
				};
				// whatever the table held outside its cells is dropped
				self.state.take_from(table.start);
				match self.tables.last_mut() {
					// nested in a cell: named there, written after its host
					Some(host) if host.cell.is_some() => {
						host.nested.push(table.to_markdown());
						self.push_str(&table.placeholder());
					}
					_ => {
						self.push_str(&table.to_markdown());
						self.state.ensure_newline();
						self.state.needs_block_separator = true;
					}
				}
			}
			"tr" | "thead" | "tbody" | "tfoot" => {}

			// ── Images (void element, fully handled in visit_element) ──
			"img" | "input" => {}

			// ── Void/self-closing ──
			"hr" | "br" => {
				// already handled in visit_element
			}

			_ => {
				if kept && self.state.is_block_element(name) {
					self.state.ensure_newline();
					self.state.needs_block_separator = true;
				}
			}
		}
	}

	fn visit_value(&mut self, cx: &VisitContext, value: &Value) {
		if let Some(passthrough) = &mut self.passthrough {
			passthrough.html.visit_value(cx, value);
			return;
		}
		self.after_element = None;
		let text = value.to_string();
		self.push_words(&text);
	}

	fn visit_comment(&mut self, cx: &VisitContext, comment: &Comment) {
		if self.strip_comments {
			return;
		}
		if let Some(passthrough) = &mut self.passthrough {
			passthrough.html.visit_comment(cx, comment);
			return;
		}
		self.flush_inline();
		self.state.ensure_block_separator();
		self.push_str("<!--");
		self.push_str(comment);
		self.push_str("-->");
		self.state.ensure_newline();
		self.state.needs_block_separator = true;
	}
}

impl DocRenderer for MarkdownRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Markdown] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		cx.check_accepts(&[MediaType::Markdown])?;
		let params = cx.request.parse_params::<MarkdownParams>()?;
		self.write_hidden |= params.hidden;
		// asked for, a document's metadata leads it as the frontmatter that
		// declares it
		#[cfg(feature = "scene")]
		if let Some(media_type) = params.frontmatter {
			let component = DocParsers::of(cx.world).metadata_type().clone();
			if let Some(block) = FrontmatterBlock::write(
				cx.world,
				cx.entity,
				&component,
				&media_type,
			)? {
				self.push_str(&block);
				self.state.needs_block_separator = true;
			}
		}
		cx.walk(self);
		self.flush_inline();
		MediaBytes::new_string(
			MediaType::Markdown,
			core::mem::take(&mut self.state.buffer),
		)
		.xok()
	}
}

impl Installer for MarkdownRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}

#[cfg(test)]
#[cfg(feature = "markdown")]
mod test {
	use super::*;
	use beet_net::prelude::*;

	/// Render the tree at `entity` with `renderer`, answering a default
	/// request.
	fn render_with(
		world: &mut World,
		entity: Entity,
		mut renderer: MarkdownRenderer,
	) -> String {
		renderer
			.render(&mut RenderContext::new(
				world,
				entity,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// Parse markdown then render it back via [`MarkdownRenderer`].
	fn roundtrip(md: &str) -> String {
		let mut world = world_ext::ui_world();
		let entity = world.spawn_empty().id();
		let bytes = MediaBytes::new_markdown(md);
		ParseContext::new(&mut world.entity_mut(entity), &bytes)
			.parse()
			.unwrap();
		render_with(&mut world, entity, MarkdownRenderer::new().with_comments())
	}

	#[beet_core::test]
	fn render_paragraph() {
		roundtrip("Hello world").trim().xpect_eq("Hello world");
	}

	#[beet_core::test]
	fn render_heading_h1() { roundtrip("# Title").trim().xpect_eq("# Title"); }

	#[beet_core::test]
	fn render_heading_h2() {
		roundtrip("## Subtitle").trim().xpect_eq("## Subtitle");
	}

	#[beet_core::test]
	fn render_emphasis() { roundtrip("*hello*").trim().xpect_eq("*hello*"); }

	#[beet_core::test]
	fn render_strong() { roundtrip("**hello**").trim().xpect_eq("**hello**"); }

	#[beet_core::test]
	fn render_link() {
		roundtrip("[click](https://example.com)")
			.trim()
			.xpect_eq("[click](https://example.com)");
	}

	#[beet_core::test]
	fn a_block_after_an_image_starts_its_own() {
		roundtrip("<div><img src=\"a.png\" alt=\"A\"/><h3>B</h3></div>")
			.trim()
			.xpect_eq("![A](a.png)\n\n### B");
	}

	#[beet_core::test]
	fn render_image() {
		roundtrip("![alt](image.png)")
			.trim()
			.xpect_eq("![alt](image.png)");
	}

	#[beet_core::test]
	fn render_unordered_list() {
		roundtrip("- alpha\n- beta")
			.trim()
			.xpect_eq("- alpha\n- beta");
	}

	/// A nested item stands in as far as the text of the one around it, which
	/// a number puts further in than a bullet.
	#[beet_core::test]
	fn nests_under_the_text_of_an_item() {
		let above = (1..10)
			.map(|item| format!("{item}. above"))
			.collect::<Vec<_>>()
			.join("\n");
		let nested = format!(
			"{above}\n   - one\n     1. deep\n10. ten\n    1. last\n    2. least"
		);
		roundtrip(&nested).trim().xpect_eq(nested.as_str());
	}

	#[beet_core::test]
	fn render_code_block() {
		roundtrip("```rust\nfn main() {}\n```")
			.trim()
			.xpect_eq("```rust\nfn main() {}\n```");
	}

	#[beet_core::test]
	fn render_inline_code() {
		roundtrip("use `foo()` here")
			.trim()
			.xpect_eq("use `foo()` here");
	}

	#[beet_core::test]
	fn render_blockquote() {
		roundtrip("> quoted text").trim().xpect_eq("> quoted text");
	}

	#[beet_core::test]
	fn render_blockquote_with_emphasis() {
		// inline elements inside a blockquote must appear after the prefix
		roundtrip("> *notable remark*")
			.trim()
			.xpect_eq("> *notable remark*");
	}

	#[beet_core::test]
	fn render_blockquote_multiline() {
		let input = "> first paragraph\n>\n> second paragraph";
		roundtrip(input).trim().xpect_eq(input);
	}

	#[beet_core::test]
	fn render_thematic_break() { roundtrip("---").trim().xpect_eq("---"); }

	#[beet_core::test]
	fn render_multiple_blocks() {
		roundtrip("# Title\n\nParagraph")
			.trim()
			.xpect_eq("# Title\n\nParagraph");
	}

	/// Asked for, a root's metadata leads its render as the frontmatter
	/// declaring it; unasked, the render is the body alone.
	#[beet_core::test]
	fn renders_doc_meta_as_frontmatter() {
		let mut world = ParsePlugin.into_world();
		let entity = world
			.spawn(DocMeta {
				title: Some("Plan".into()),
				..default()
			})
			.id();
		ParseContext::new(
			&mut world.entity_mut(entity),
			&MediaBytes::new_markdown("# Plan"),
		)
		.parse()
		.unwrap();
		let mut render = |request: RequestParts| {
			MarkdownRenderer::new()
				.render(&mut RenderContext::new(&mut world, entity, &request))
				.unwrap()
				.to_string()
		};
		let asked = |format: &str| {
			RequestParts::default().with_param("frontmatter", format)
		};
		render(asked("toml"))
			.xpect_eq("+++\ntitle = \"Plan\"\n+++\n\n# Plan\n");
		render(asked("yaml")).xpect_eq("---\ntitle: Plan\n---\n\n# Plan\n");
		render(RequestParts::default()).xpect_eq("# Plan\n");
		MarkdownRenderer::new()
			.render(&mut RenderContext::new(&mut world, entity, &asked("html")))
			.unwrap_err()
			.to_string()
			.xpect_contains("is not a frontmatter format");
	}

	#[beet_core::test]
	fn render_comment() {
		roundtrip("<!-- hello -->")
			.trim()
			.xpect_eq("<!-- hello -->");
	}

	/// A comment is an authoring note, so a page leaves it out.
	#[beet_core::test]
	fn strips_comments_by_default() {
		let mut world = world_ext::ui_world();
		let entity = world.spawn_empty().id();
		let bytes = MediaBytes::new_markdown("<!-- note -->\n\n# Title\n");
		ParseContext::new(&mut world.entity_mut(entity), &bytes)
			.parse()
			.unwrap();
		render_with(&mut world, entity, MarkdownRenderer::new())
			.xpect_eq("# Title\n");
	}

	#[cfg(feature = "scene")]
	/// Parse HTML (with entities), then render as markdown.
	fn render_unescaped(html: &str) -> String {
		render_html_with(html, MarkdownRenderer::new())
	}

	#[cfg(feature = "scene")]
	/// Parse HTML, then render it with `renderer`.
	fn render_html_with(html: &str, renderer: MarkdownRenderer) -> String {
		let mut world = world_ext::ui_world();
		let entity = world.spawn_empty().id();
		let bytes = MediaBytes::new_html(html);
		ParseContext::new(&mut world.entity_mut(entity), &bytes)
			.parse()
			.unwrap();
		render_with(&mut world, entity, renderer)
	}

	#[cfg(feature = "scene")]
	const VIDEO: &str = "<p>before</p><video controls><source src=\"clip.mp4\" type=\"video/mp4\">no video here</video><p>after</p>";

	/// An embedded element is written whole as html by default, its children
	/// and fallback text with it, a block of its own between blocks.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn passes_embedded_html_through() {
		render_unescaped(VIDEO).xpect_eq(
			"before\n\n<video controls><source src=\"clip.mp4\" type=\"video/mp4\" />no video here</video>\n\nafter\n",
		);
	}

	/// An embedded element inside a paragraph stays among its words.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn passes_inline_html_through() {
		render_unescaped("<p>see <svg><text>x &amp; y</text></svg> here</p>")
			.xpect_eq("see <svg><text>x &amp; y</text></svg> here\n");
	}

	/// An embedded element that is decoration writes nothing, its link left
	/// with its words, unless hidden elements are asked for.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn skips_decoration() {
		const ICON: &str = r#"<p><a href="/docs"><svg aria-hidden="true"><path d="M4 6h16"/></svg>Docs</a></p>"#;
		render_html_with(ICON, MarkdownRenderer::new())
			.xpect_eq("[Docs](/docs)\n");
		render_html_with(ICON, MarkdownRenderer::new().with_hidden())
			.xpect_contains("<svg aria-hidden=\"true\">");
	}

	/// A `hidden` element writes nothing, as the web and the terminal show
	/// nothing of it.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn skips_hidden_elements() {
		render_html_with(
			"<p>shown</p><article hidden><p>a hidden card</p></article><p>after</p>",
			MarkdownRenderer::new(),
		)
		.xpect_eq("shown\n\nafter\n");
	}

	/// A card article writes as markdown authors one, so a deck dumps card by
	/// card and reads back as the same cards; asked for, a hidden one writes
	/// too, keeping its `hidden`.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn writes_card_articles_as_authored() {
		let deck = "<article data-card><h1>One</h1><hr/><p>Notes.</p></article>\
			<article data-card hidden><h1>Two</h1></article><article class=\"wide\"><p>Plain.</p></article>";
		render_html_with(deck, MarkdownRenderer::new()).xpect_eq(
			"<article data-card>\n\n# One\n\n---\n\nNotes.\n\n</article>\n\nPlain.\n",
		);
		let whole =
			render_html_with(deck, MarkdownRenderer::new().with_hidden());
		whole.clone().xpect_eq(
			"<article data-card>\n\n# One\n\n---\n\nNotes.\n\n</article>\n\n\
			 <article data-card hidden>\n\n# Two\n\n</article>\n\nPlain.\n",
		);
		let mut world = world_ext::ui_world();
		let entity = world.spawn_empty().id();
		ParseContext::new(
			&mut world.entity_mut(entity),
			&MediaBytes::new_markdown(&whole),
		)
		.parse()
		.unwrap();
		render_with(&mut world, entity, MarkdownRenderer::new().with_hidden())
			.xpect_eq(whole);
	}

	/// The words alone write nothing for an embedded element.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn text_passthrough_skips_embedded() {
		render_html_with(
			VIDEO,
			MarkdownRenderer::new()
				.with_html_passthrough(HtmlPassthrough::Text),
		)
		.xpect_eq("before\n\nafter\n");
	}

	/// Every textless tag passes through under `All`, a `<style>` with it;
	/// the default skips one.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn all_passthrough_keeps_metadata() {
		let html = "<style>p { color: red; }</style><p>hi</p>";
		render_html_with(
			html,
			MarkdownRenderer::new().with_html_passthrough(HtmlPassthrough::All),
		)
		.xpect_eq("<style>p { color: red; }</style>\n\nhi\n");
		render_unescaped(html).xpect_eq("hi\n");
	}

	/// A markdown file carrying a raw `<video>` reads back as it was written.
	#[beet_core::test]
	fn roundtrips_raw_video() {
		let md =
			"# Clip\n\n<video src=\"clip.mp4\" controls></video>\n\nAfter\n";
		roundtrip(md).xpect_eq(md);
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn unescape_html_entities_in_text() {
		render_unescaped("<p>a &amp; b</p>")
			.trim()
			.xpect_eq("a & b");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn unescape_angle_brackets_in_text() {
		render_unescaped("<p>&lt;div&gt;</p>")
			.trim()
			.xpect_eq("<div>");
	}

	#[beet_core::test]
	fn render_table() {
		roundtrip("| a | b |\n|---|---|\n| c | d \\| e |")
			.trim()
			.xpect_eq("| a | b |\n|---|---|\n| c | d \\| e |");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_html_table() {
		render_unescaped(
			"<p>before</p><table><tr><td><p>one</p><p>two</p></td><td colspan=\"2\">x</td></tr><tr><td>a</td></tr></table><p>after</p>",
		)
		.trim()
		.xpect_eq("before\n\n| one<br>two | x |  |\n|---|---|---|\n| a |  |  |\n\nafter");
	}

	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn render_inline_html() {
		render_unescaped(
			"<p><mark>due</mark> <span>plain</span> <span style=\"color: #FF0000\">red</span></p>",
		)
		.trim()
		.xpect_eq("<mark>due</mark> plain <span style=\"color: #FF0000\">red</span>");
	}

	/// A block opening a list item stays on the item's line, whatever block
	/// ended in an item before it, ie a sidebar's disclosure groups.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn block_opens_on_its_item_line() {
		render_unescaped(
			"<ul><li><details><summary>blog</summary></details></li>\
			 <li><a href=\"/counter\">counter</a></li>\
			 <li><details><summary>docs</summary></details></li></ul>",
		)
		.xpect_eq("- blog\n- [counter](/counter)\n- docs\n");
	}

	/// A block after an item's nested list is a block of its own, never a
	/// continuation of the nested item's line.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn block_after_nested_list_is_its_own() {
		render_unescaped(
			"<ul><li><a href=\"/a\">a</a><ul><li>note</li></ul><p>more</p></li>\
			 <li>b</li></ul>",
		)
		.xpect_eq("- [a](/a)\n  - note\n\nmore\n- b\n");
	}

	/// Items with nothing between them stay apart, ie a nav's links or a
	/// pair of buttons, while adjacent formatting runs still join.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn spaces_adjacent_items() {
		render_unescaped(
			"<nav><a href=\"/docs\">Docs</a><a href=\"/blog\">Blog</a><strong>new</strong></nav>\
			 <p><button>More</button><button>Less</button></p>",
		)
		.trim()
		.xpect_eq("[Docs](/docs) [Blog](/blog) **new**\n\nMore Less");
		// punctuation closes onto the link it ends, a styled run or not
		render_unescaped(
			"<p><a href=\"/u\">u</a><span style=\"color: #404040\">. Then</span></p>",
		)
		.xpect_eq("[u](/u)<span style=\"color: #404040\">. Then</span>\n");
	}

	/// A tree read from a richer format reads as a person writes markdown:
	/// edge whitespace outside its emphasis, two wrappers of one look as one,
	/// an empty wrapper or block unwritten.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn writes_inline_looks_as_a_person_would() {
		render_unescaped(
			"<p><strong>Date </strong>due<em> soon</em></p>\
			 <p><mark>(Insert</mark><mark> name)</mark> <strong>a</strong><strong>b</strong><strong></strong></p>\
			 <p></p><h2> </h2><p>last<br></p><p><strong><br></strong></p>",
		)
		.xpect_eq("**Date** due *soon*\n\n<mark>(Insert name)</mark> **ab**\n\nlast\n");
	}

	/// A table's caption sits above it, and a table nested in a cell, which
	/// GFM cannot hold, is named in the cell and follows its host.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn writes_captions_and_nested_tables() {
		render_unescaped(
			"<table><caption>t1</caption><tr><td>a</td><td>\
			 <table><caption>t2</caption><tr><td>x</td></tr></table>\
			 </td></tr></table>",
		)
		.xpect_eq(
			"t1\n\n| a | [table t2] |\n|---|---|\n\nt2\n\n| x |\n|---|\n",
		);
	}

	/// A table opens a block of its own, never the tail of a line of text,
	/// ie the link of the list item holding it.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn table_opens_its_own_block() {
		render_unescaped(
			"<ul><li><a href=\"/a\">/a</a><table><tr><td>x</td></tr></table></li></ul>",
		)
		.xpect_eq("- [/a](/a)\n\n| x |\n|---|\n");
	}

	/// A checkbox reads as a task list writes it.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn writes_checkboxes() {
		roundtrip("- [x] done\n- [ ] not yet")
			.trim()
			.xpect_eq("- [x] done\n- [ ] not yet");
		render_unescaped("<p><input type=\"checkbox\"> Surveys</p>")
			.xpect_eq("[ ] Surveys\n");
		// the box's value is its state, over the authored `checked`
		let mut world = world_ext::ui_world();
		let entity = world
			.spawn(rsx! {
				<p><input type="checkbox" checked {Value::Bool(false)}/>" Surveys"</p>
			})
			.id();
		MarkdownRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				entity,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
			.xpect_eq("[ ] Surveys\n");
	}

	#[beet_core::test]
	fn plain_text_passes_through() {
		roundtrip("hello world").trim().xpect_eq("hello world");
	}
}
