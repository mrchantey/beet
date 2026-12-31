//! The hand-written recursive-descent markup parser.
//!
//! One grammar in three dialects, selected by [`BsxParseConfig::bsx`],
//! [`BsxParseConfig::html`] or [`BsxParseConfig::xml`]. Their behavior is
//! defined by [`MarkupDialect`]. [`BsxParseConfig`] gates the value grammar,
//! `{..}` blocks and `bx:` directives, so the HTML-only and XML modes are
//! real, tested configurations. How BSX spells an attribute's value, one
//! balanced value never braced, is stated once in `beet_scene`'s `bsx` module
//! docs, "Values".
//! The parser produces a [`BsxNode`] tree, each node with the range it was
//! written at, which `beet_scene`'s `BsxParser` lowers into a scene.

use super::ast::*;
use super::cursor::Cursor;
use super::open_tag::OpenTag;
use super::span::*;
use super::value::*;
use crate::prelude::*;
use core::ops::Range;

/// Configuration selecting the dialect a markup source is read in.
#[derive(Debug, Default, Clone)]
pub struct BsxParseConfig {
	/// The dialect.
	pub dialect: MarkupDialect,
}

/// The dialects of the one markup grammar.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MarkupDialect {
	/// The full BSX grammar, more or less a superset of HTML, adding the
	/// value grammar (unquoted attribute values, `{..}` text blocks, bare
	/// spreads) and `bx:` directives. Where the two collide BSX's reading
	/// wins: a `{` in text opens an expression, and an unquoted attribute
	/// value is always one (`align=Center`), so HTML's unquoted string
	/// (`charset=utf-8`) is refused and must be quoted. Every tag but a void
	/// one is closed, by its own name, where HTML lets a `</p>` be left out.
	#[default]
	Bsx,
	/// HTML: the BSX surface disabled, so lowercase tags, string attributes,
	/// text and comments, with void and raw text elements as HTML has them. A
	/// closing tag may be left out, any one closing whatever is open.
	Html,
	/// XML: HTML's markup read exactly as written. Tags keep their case and
	/// may carry a `.`, no element is void or raw text, whitespace is kept
	/// wherever it falls, a literal tab or line break in an attribute value
	/// is the space the specification normalizes it to, and every tag is
	/// closed by its own name.
	Xml,
}

impl BsxParseConfig {
	/// The full BSX grammar.
	pub fn bsx() -> Self {
		Self {
			dialect: MarkupDialect::Bsx,
		}
	}
	/// HTML-only: the BSX surface disabled.
	pub fn html() -> Self {
		Self {
			dialect: MarkupDialect::Html,
		}
	}
	/// XML: markup as written, see [`MarkupDialect::Xml`].
	pub fn xml() -> Self {
		Self {
			dialect: MarkupDialect::Xml,
		}
	}
	/// The media types a dialect reads, one per dialect.
	pub const MEDIA_TYPES: [MediaType; 3] =
		[MediaType::Bsx, MediaType::Html, MediaType::Xml];

	/// The dialect `media_type` is read in, `None` for a non-markup type.
	pub fn from_media_type(media_type: &MediaType) -> Option<Self> {
		match media_type {
			MediaType::Bsx => Some(Self::bsx()),
			MediaType::Html => Some(Self::html()),
			MediaType::Xml => Some(Self::xml()),
			_ => None,
		}
	}
	/// Whether the BSX surface is enabled.
	pub fn is_bsx(&self) -> bool { self.dialect == MarkupDialect::Bsx }
	/// Whether every tag must be closed by its own name, all but HTML's.
	pub fn pairs_tags(&self) -> bool { self.dialect != MarkupDialect::Html }
	/// Whether markup is read as XML.
	pub fn is_xml(&self) -> bool { self.dialect == MarkupDialect::Xml }
}

/// Refuse a tag naming a reserved word in another's spelling, with the
/// spelling to use, rather than hold it as an unregistered tag: a slot
/// placeholder is HTML's lowercase `<slot>`, and another document is an
/// [`Instance`].
pub(super) fn refuse_reserved_tag(tag: &str) -> Result {
	match tag {
		"Template" => bevybail!(
			"`<Template>` is no tag: another document is \
			 `<Instance document=\"./other.bsx\"/>`, and a prefab is HTML's \
			 `<template>`"
		),
		"Slot" => bevybail!(
			"`<Slot>` is spelled `<slot>`, HTML's own element: `<slot/>` for \
			 the default slot, `<slot name=\"..\"/>` for a named one"
		),
		_ => Ok(()),
	}
}


impl BsxNode {
	/// Parse a full document into a flat list of root nodes.
	pub fn parse_document(
		source: &str,
		config: &BsxParseConfig,
	) -> Result<Vec<BsxNode>> {
		let mut cursor = Cursor::new(source);
		// a byte order mark announces the encoding, it is no content
		cursor.eat("\u{FEFF}");
		let nodes = parse_nodes(&mut cursor, config, &mut Vec::new());
		let mut nodes = cursor.locate(nodes)?;
		// a closing tag with nothing open ends the run
		if config.pairs_tags() && !cursor.is_eof() {
			take_close(&mut cursor, config, &[])?;
		}
		// xml keeps every character
		if !config.is_xml() {
			normalize_whitespace(&mut nodes);
		}
		Ok(nodes)
	}
}

/// Drop insignificant inter-element whitespace from a node tree, the runtime BSX
/// twin of the `rsx!` macro's compile-time trim and the browser's collapsing.
///
/// A whitespace-only [`BsxNode::Text`] is insignificant when neither neighbour
/// (or a list edge) is inline content (text or an `{expr}`): formatting
/// indentation between tags. Whitespace touching inline content stays,
/// collapsing to a single space at render, as does a run on one line between
/// two [`Element::INLINE_ELEMENTS`] tags, ie `<b>a</b> <i>b</i>`, the way JSX
/// keeps a space but not a line break. Recurses, but skips `<pre>`-family
/// elements whose whitespace is meaningful.
fn normalize_whitespace(nodes: &mut Vec<BsxNode>) {
	// a text/`{expr}` neighbour makes adjacent whitespace inline-significant.
	let is_inline = |node: &BsxNode| {
		matches!(node, BsxNode::Text(text) if !text.trim().is_empty())
			|| matches!(node, BsxNode::Expr(_))
	};
	let is_inline_tag = |node: &BsxNode| {
		matches!(node, BsxNode::Element(element)
			if Element::INLINE_ELEMENTS.contains(&element.tag.as_str()))
	};
	// an insignificant node is a whitespace-only text run with no inline neighbour
	// (between block tags or comments), so it drops like the browser collapses it.
	let keep: Vec<bool> = nodes
		.iter()
		.enumerate()
		.map(|(index, node)| {
			let prev = index.checked_sub(1).and_then(|prev| nodes.get(prev));
			let next = nodes.get(index + 1);
			let BsxNode::Text(text) = node else {
				return true;
			};
			let word_break = !text.contains('\n')
				&& prev.is_some_and(is_inline_tag)
				&& next.is_some_and(is_inline_tag);
			!text.trim().is_empty()
				|| prev.is_some_and(is_inline)
				|| next.is_some_and(is_inline)
				|| word_break
		})
		.collect();
	let mut keep = keep.into_iter();
	nodes.retain(|_| keep.next().unwrap_or(true));
	// recurse into element children, leaving `<pre>`-family content verbatim.
	for node in nodes.iter_mut() {
		if let BsxNode::Element(element) = node {
			if !Element::PRE_ELEMENTS.contains(&element.tag.as_str()) {
				normalize_whitespace(&mut element.children);
			}
		}
	}
}

/// Parse a run of sibling nodes until EOF or a closing tag, which is its
/// caller's to read, `open` being the tags they are within.
fn parse_nodes(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
	open: &mut Vec<OpenTag>,
) -> Result<Vec<BsxNode>> {
	let mut nodes = Vec::new();
	while !cursor.is_eof() && !cursor.starts_with("</") {
		if let Some(node) = parse_node(cursor, config, open)? {
			nodes.push(node);
		}
	}
	Ok(nodes)
}

/// Take the closing tag here, checked to close the last of `open` in a dialect
/// that [pairs](BsxParseConfig::pairs_tags) its tags.
fn take_close(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
	open: &[OpenTag],
) -> Result {
	let start = cursor.offset();
	cursor.eat("</");
	cursor.skip_ws();
	let tag = cursor.take_while(|ch| is_name_char(ch, config));
	if config.pairs_tags() {
		OpenTag::check_close(open, tag, cursor.span(start))?;
	}
	cursor.skip_ws();
	if !cursor.eat(">") && config.pairs_tags() {
		return Err(SourceError::located(
			bevyhow!("expected `>` to end the closing tag `</{tag}>`"),
			start,
		));
	}
	Ok(())
}

/// Parse a single node: comment, CDATA section, processing instruction,
/// doctype, element, `{..}` block, or text.
fn parse_node(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
	open: &mut Vec<OpenTag>,
) -> Result<Option<BsxNode>> {
	let start = cursor.offset();
	let spanned = |cursor: &Cursor, text: &str| {
		Spanned::new(text.to_string(), cursor.span(start))
	};
	// HTML reads one never closed to the end, as it reads a tag
	let closes = config.pairs_tags();
	if let Some(content) = cursor.take_enclosed("<!--", "-->", closes)? {
		return Ok(Some(BsxNode::Comment(spanned(cursor, content))));
	}
	if let Some(content) = cursor.take_enclosed("<![CDATA[", "]]>", true)? {
		return Ok(Some(BsxNode::CData(spanned(cursor, content))));
	}
	if let Some(content) = cursor.take_enclosed("<?", "?>", true)? {
		return Ok(Some(BsxNode::ProcessingInstruction(spanned(
			cursor, content,
		))));
	}
	if let Some(raw) = cursor.take_enclosed("<!", ">", closes)? {
		// drop the leading `DOCTYPE` keyword, keep the value.
		let value = raw
			.trim()
			.strip_prefix("DOCTYPE")
			.or_else(|| raw.trim().strip_prefix("doctype"))
			.unwrap_or(raw)
			.trim();
		return Ok(Some(BsxNode::Doctype(spanned(cursor, value))));
	}
	if cursor.starts_with("<") {
		return parse_element(cursor, config, open).map(Some);
	}
	// a text-position `{..}` block, only in BSX mode.
	if config.is_bsx() && cursor.peek() == Some('{') {
		return parse_text_block(cursor).map(Some);
	}
	parse_text(cursor, config)
}

/// Parse prose text up to the next `<` (and, in BSX mode, the next unescaped
/// `{`). Returns `None` for empty runs so resolution never spawns blank text.
fn parse_text(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
) -> Result<Option<BsxNode>> {
	let start = cursor.offset();
	let text =
		cursor.take_while(|ch| ch != '<' && !(config.is_bsx() && ch == '{'));
	if text.is_empty() {
		// avoid an infinite loop on a stray char we did not consume.
		if !cursor.is_eof() {
			cursor.bump();
		}
		return Ok(None);
	}
	// decode character references in prose text (`&amp;` -> `&`); valid in both
	// XML-inspired BSX and HTML, and required for the renderer round-trip.
	Ok(Some(BsxNode::Text(Spanned::new(
		html_ext::decode_references(text),
		cursor.span(start),
	))))
}

/// Parse a text-position `{..}` block into a value expression.
fn parse_text_block(cursor: &mut Cursor) -> Result<BsxNode> {
	let start = cursor.offset();
	let expr = take_braced(cursor)?.read(parse_value_expr)?;
	Ok(BsxNode::Expr(Spanned::new(expr, cursor.span(start))))
}

/// Parse a `<tag ..>..</tag>` or `<tag ../>` element within `open`.
fn parse_element(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
	open: &mut Vec<OpenTag>,
) -> Result<BsxNode> {
	let start = cursor.offset();
	cursor.eat("<");
	cursor.skip_ws();
	let tag = cursor.take_while(|ch| is_name_char(ch, config)).to_string();
	if tag.is_empty() {
		bevybail!("expected a tag name after `<`");
	}
	// a tag-position component literal (`<Name("x")/>`, `<LogLike::Message("hi")/>`,
	// `<Greet{name:"world"}/>`) parses with the same sub-parser as a `{..}` spread,
	// building the component from the literal. The element's `tag` becomes the base
	// segment so the registry classifies the component; the close tag matches it.
	let (tag, tag_literal) = parse_tag_literal(cursor, tag, config)?;
	if config.is_bsx() {
		refuse_reserved_tag(&tag)
			.map_err(|error| SourceError::located(error, start))?;
	}
	let attributes = parse_attributes(cursor, config)?;
	cursor.skip_ws();
	let self_closing = cursor.eat("/>");
	if !self_closing && !cursor.eat(">") {
		bevybail!("expected `>` or `/>` to close opening tag `<{tag}>`");
	}

	// xml has no void elements: an element is empty only when written so
	let void =
		!config.is_xml() && html_ext::VOID_ELEMENTS.contains(&tag.as_str());
	if self_closing || void {
		return Ok(BsxNode::Element(BsxElement {
			tag,
			tag_literal,
			key: None,
			attributes,
			children: Vec::new(),
			self_closing: true,
			span: cursor.span(start),
		}));
	}

	open.push(OpenTag::new(tag.as_str(), cursor.span(start)));

	// raw-text elements (script/style) take their content verbatim; xml has
	// none, a `<script>` there being markup like any other element.
	let children = if !config.is_xml()
		&& html_ext::RAW_TEXT_ELEMENTS.contains(&tag.as_str())
	{
		let close = format!("</{tag}");
		let raw_start = cursor.offset();
		let raw = cursor.take_until(&close);
		let mut kids = Vec::new();
		if !raw.is_empty() {
			kids.push(BsxNode::Text(Spanned::new(
				raw.to_string(),
				cursor.span(raw_start),
			)));
		}
		kids
	} else {
		parse_nodes(cursor, config, open)?
	};

	// html lets an element end with the document
	if cursor.starts_with("</") {
		take_close(cursor, config, open)?;
	} else if let Some(tag) = open.last().filter(|_| config.pairs_tags()) {
		return Err(tag.never_closed());
	}
	open.pop();

	Ok(BsxNode::Element(BsxElement {
		tag,
		tag_literal,
		key: None,
		attributes,
		children,
		self_closing: false,
		span: cursor.span(start),
	}))
}

/// Detect and parse a tag-position component literal, returning the base
/// component name and the literal. The `tag` was already read by the cursor; a
/// literal is present when its first char is uppercase and either the tag is
/// `::`-qualified (an enum variant, eg `LogLike::Message`) or the next char opens a
/// tuple/struct body (`(`/`{`). The literal's fields parse via the shared
/// [`parse_named_fields`]; the returned `tag` is the segment before `::` (so
/// `LogLike::Message` classifies as `LogLike`, `Name` stays `Name`), and the close tag
/// matches that base. Outside BSX mode (HTML), or for a plain tag, the tag is
/// returned unchanged with no literal.
fn parse_tag_literal(
	cursor: &mut Cursor,
	tag: String,
	config: &BsxParseConfig,
) -> Result<(String, Option<NamedLiteral>)> {
	let uppercase = tag.starts_with(|ch: char| ch.is_uppercase());
	let opens_fields = matches!(cursor.peek(), Some('(') | Some('{'));
	if !config.is_bsx() || !uppercase || !(tag.contains("::") || opens_fields) {
		return Ok((tag, None));
	}
	let fields = parse_named_fields(cursor)?;
	let base = tag.split("::").next().unwrap_or(&tag).to_string();
	let literal = NamedLiteral {
		name: tag.into(),
		fields,
	};
	Ok((base, Some(literal)))
}

impl BsxAttribute {
	/// The attributes the `range` of `source` lists, read as a BSX tag writes
	/// them, ie a markdown fence's `render form=text`: a bare key a flag,
	/// `key="text"` a string and `key=value` the value grammar.
	///
	/// ## Errors
	/// Errors on anything that is no attribute, placed in `source`.
	pub fn parse_list(source: &str, range: Range<usize>) -> Result<Vec<Self>> {
		Cursor::within(source, range).read(|cursor| {
			let attributes = parse_attributes(cursor, &BsxParseConfig::bsx())?;
			match cursor.is_eof() {
				true => attributes.xok(),
				false => bevybail!("expected an attribute"),
			}
		})
	}
}

/// Parse the attribute list of an opening tag up to `>` or `/>`.
pub(super) fn parse_attributes(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
) -> Result<Vec<BsxAttribute>> {
	let mut attributes = Vec::new();
	loop {
		cursor.skip_ws();
		match cursor.peek() {
			None => break,
			Some('>') => break,
			Some('/') if cursor.starts_with("/>") => break,
			// a bare-position spread `<el {..}>`, BSX only.
			Some('{') if config.is_bsx() => {
				let start = cursor.offset();
				let spread = take_braced(cursor)?.read(parse_spread)?;
				attributes.push(
					BsxAttribute::spread(spread).with_span(cursor.span(start)),
				);
			}
			Some('{') => {
				bevybail!(
					"`{{..}}` spreads require bsx, ie a `.bsx` or `.mdx` document"
				)
			}
			_ => attributes.push(parse_attribute(cursor, config)?),
		}
	}
	Ok(attributes)
}

/// Parse a single `key`, `key="value"`, or (BSX) `key=value`.
fn parse_attribute(
	cursor: &mut Cursor,
	config: &BsxParseConfig,
) -> Result<BsxAttribute> {
	let start = cursor.offset();
	let key = cursor
		.take_while(|ch| is_attr_key_char(ch) || (config.is_xml() && ch == '.'))
		.to_string();
	if key.is_empty() {
		bevybail!("expected an attribute name");
	}
	if !config.is_bsx() && key.starts_with("bx:") {
		return Err(SourceError::located(
			bevyhow!(
				"`bx:` directives require bsx, ie a `.bsx` or `.mdx` document"
			),
			start,
		));
	}
	cursor.skip_ws();
	if !cursor.eat("=") {
		return BsxAttribute::new(key, AttrValue::Flag)
			.with_span(cursor.span(start))
			.xok();
	}
	cursor.skip_ws();
	let value = match cursor.peek() {
		Some('"' | '\'') => {
			let written = parse_attr_string(cursor)?;
			AttrValue::Str(match config.dialect {
				// a bsx string is authored as is, its `&&` a script's
				MarkupDialect::Bsx => written,
				MarkupDialect::Html => html_ext::decode_references(&written),
				// a literal tab or line break is the space the specification
				// normalizes it to, while a reference to one, `&#xA;`, is kept
				MarkupDialect::Xml => html_ext::decode_references(
					&written.replace(['\t', '\n', '\r'], " "),
				),
			})
		}
		// the value grammar, BSX only: `min=1`, `align=Center`,
		// `features=["a", "b"]`, `props={title:"Hi"}`, `value=$record:foo=42`.
		// Always an expression, so an html string, ie `charset=utf-8`, is
		// refused whole rather than read in part: quote it.
		_ if config.is_bsx() => attribute_value(cursor, &key, start)?,
		// an unquoted html value, ie `<meta charset=utf-8>`, its references
		// decoded as a quoted one's are
		Some(_) if config.dialect == MarkupDialect::Html => {
			let written = cursor.take_while(is_unquoted_value_char);
			if written.is_empty() {
				bevybail!("attribute `{key}` has an empty unquoted value");
			}
			AttrValue::Str(html_ext::decode_references(written))
		}
		_ => {
			bevybail!(
				"attribute `{key}` requires a quoted value in {:?} mode",
				config.dialect
			)
		}
	};
	BsxAttribute::new(key, value)
		.with_span(cursor.span(start))
		.xok()
}

/// Parse a quoted attribute string (single or double quotes).
fn parse_attr_string(cursor: &mut Cursor) -> Result<String> {
	let quote = cursor.bump().unwrap();
	let mut out = String::new();
	while let Some(ch) = cursor.bump() {
		if ch == quote {
			return Ok(out);
		}
		out.push(ch);
	}
	bevybail!("unterminated attribute string")
}

/// Consume a balanced `{..}` block, answering a cursor over the inner text
/// (braces stripped).
pub(super) fn take_braced<'a>(cursor: &mut Cursor<'a>) -> Result<Cursor<'a>> {
	let open = cursor.offset();
	cursor.eat("{");
	let start = cursor.offset();
	let mut depth = 1usize;
	while let Some(ch) = cursor.bump() {
		match ch {
			'{' => depth += 1,
			'}' => {
				depth -= 1;
				if depth == 0 {
					return cursor.nested(start..cursor.offset() - 1).xok();
				}
			}
			// a `}` inside a string does not close the block
			'"' => skip_string(cursor).map_err(|_| {
				SourceError::located(
					bevyhow!("unterminated string in a `{{..}}` block"),
					open,
				)
			})?,
			_ => {}
		}
	}
	Err(SourceError::located(
		bevyhow!("unterminated `{{..}}` block"),
		open,
	))
}

/// Whether `ch` is valid in a tag name (incl `::` for `<path::to::X>`).
pub(super) fn is_tag_char(ch: char) -> bool {
	ch.is_alphanumeric() || ch == '-' || ch == '_' || ch == ':'
}

/// Whether `ch` continues an element name in `config`'s dialect: a tag char,
/// or a `.` in xml, ie `<x14ac.dyDescent>`.
fn is_name_char(ch: char, config: &BsxParseConfig) -> bool {
	is_tag_char(ch) || (config.is_xml() && ch == '.')
}

/// Whether `ch` is valid in an attribute key (incl `:` for `bx:scope`).
pub(super) fn is_attr_key_char(ch: char) -> bool {
	ch.is_alphanumeric() || ch == '-' || ch == '_' || ch == ':'
}

/// Read a BSX attribute value: one balanced value of the value grammar,
/// needing no braces, so a `{..}` there is a struct. One that fails to read
/// as a struct while its inner text reads as a value is refused with the
/// spelling to write, ie `` `min={1}` is `min=1` ``.
fn attribute_value(
	cursor: &mut Cursor,
	key: &str,
	start: usize,
) -> Result<AttrValue> {
	let value_start = cursor.offset();
	take_value(cursor).map_err(|error| SourceError::located(error, start))?;
	let value = cursor.nested(value_start..cursor.offset());
	let written = value.rest();
	value
		.read(parse_value_expr)
		.map(AttrValue::Expr)
		.map_err(|error| {
			let unbraced = written
				.strip_prefix('{')
				.and_then(|inner| inner.strip_suffix('}'))
				.map(str::trim)
				.filter(|inner| {
					Cursor::new(inner).read(parse_value_expr).is_ok()
				});
			match unbraced {
				Some(inner) => SourceError::located(
					bevyhow!(
						"`{key}={written}` is `{key}={inner}`: a value after `=` \
					 needs no braces, a `{{..}}` there being a struct"
					),
					start,
				),
				None => error,
			}
		})
}

/// Take a BSX attribute value: one balanced value, ended outside any
/// bracket or string by whitespace, `>` or `/>`, so a list or literal reads
/// whole (`features=["a", "b"]`) and an address's `/` reads on, ie
/// `value=$entity:slider/Slider.value/>`.
///
/// ## Errors
/// Errors naming the bracket a value leaves open, or the one a mismatched
/// close meets.
pub(super) fn take_value(cursor: &mut Cursor) -> Result {
	let mut open = Vec::<char>::new();
	while let Some(ch) = cursor.peek() {
		if open.is_empty()
			&& (ch.is_whitespace() || ch == '>' || cursor.starts_with("/>"))
		{
			break;
		}
		cursor.bump();
		match ch {
			'[' | '(' | '{' => open.push(ch),
			']' | ')' | '}' => match open.pop() {
				Some(opened) if closer(opened) == ch => {}
				Some(opened) => bevybail!(
					"`{ch}` closes the `{opened}` of a value, which \
					 `{}` closes",
					closer(opened)
				),
				None => bevybail!("`{ch}` closes nothing in a value"),
			},
			'"' => skip_string(cursor)?,
			_ => {}
		}
	}
	match open.last() {
		Some(opened) => bevybail!(
			"a value leaves `{opened}` open, close it with `{}`",
			closer(*opened)
		),
		None => Ok(()),
	}
}

/// The bracket closing `open`.
fn closer(open: char) -> char {
	match open {
		'[' => ']',
		'(' => ')',
		_ => '}',
	}
}

/// Consume the rest of a value grammar string, its opening `"` already
/// taken, honoring `\` escapes.
fn skip_string(cursor: &mut Cursor) -> Result {
	while let Some(ch) = cursor.bump() {
		match ch {
			'"' => return Ok(()),
			'\\' => {
				cursor.bump();
			}
			_ => {}
		}
	}
	bevybail!("a value leaves a `\"` string open")
}

/// Whether `ch` continues an unquoted attribute value: anything but
/// whitespace and `>`, as the specification's tokenizer reads one (a quote,
/// `=`, `<` or a backtick inside it is an error it keeps reading past), so
/// `<a href=?a=1>`'s value is `?a=1` and `<br class=a/>`'s is `a/`.
fn is_unquoted_value_char(ch: char) -> bool { !ch.is_whitespace() && ch != '>' }

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn simple_element() {
		let nodes =
			BsxNode::parse_document("<div>hi</div>", &BsxParseConfig::bsx())
				.unwrap();
		let BsxNode::Element(el) = &nodes[0] else {
			panic!("expected element");
		};
		el.tag.clone().xpect_eq("div".to_string());
		el.children.len().xpect_eq(1);
	}

	#[crate::test]
	fn nested_and_text() {
		let nodes = BsxNode::parse_document(
			"<div><span>inner</span></div>",
			&BsxParseConfig::bsx(),
		)
		.unwrap();
		let BsxNode::Element(div) = &nodes[0] else {
			panic!("expected div");
		};
		let BsxNode::Element(span) = &div.children[0] else {
			panic!("expected span");
		};
		span.tag.clone().xpect_eq("span".to_string());
	}

	#[crate::test]
	fn attributes() {
		let nodes = BsxNode::parse_document(
			"<div class=\"card\" disabled/>",
			&BsxParseConfig::bsx(),
		)
		.unwrap();
		let BsxNode::Element(el) = &nodes[0] else {
			panic!("expected element");
		};
		el.attributes.len().xpect_eq(2);
		el.attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("card".to_string()));
		el.attributes[1].value.clone().xpect_eq(AttrValue::Flag);
	}

	#[crate::test]
	fn void_element() {
		let nodes =
			BsxNode::parse_document("<br>after", &BsxParseConfig::bsx())
				.unwrap();
		let BsxNode::Element(el) = &nodes[0] else {
			panic!("expected br");
		};
		el.children.is_empty().xpect_true();
		matches!(nodes[1], BsxNode::Text(_)).xpect_true();
	}

	#[crate::test]
	fn text_block_expr() {
		let nodes = BsxNode::parse_document(
			"<p>{$record:count}</p>",
			&BsxParseConfig::bsx(),
		)
		.unwrap();
		let BsxNode::Element(el) = &nodes[0] else {
			panic!("expected p");
		};
		matches!(el.children[0], BsxNode::Expr(_)).xpect_true();
	}

	#[crate::test]
	fn tag_position_literal() {
		// a tuple/struct/enum tag-position literal parses into `tag_literal`, with
		// `tag` reduced to the base component name (the segment before `::`).
		let element = |source: &str| -> BsxElement {
			let nodes = BsxNode::parse_document(source, &BsxParseConfig::bsx())
				.unwrap();
			let BsxNode::Element(element) = nodes.into_iter().next().unwrap()
			else {
				panic!("expected an element");
			};
			element
		};
		// tuple form: base tag unchanged, literal carries the tuple field.
		let name = element("<Name(\"x\")/>");
		name.tag.clone().xpect_eq("Name".to_string());
		let literal = name.tag_literal.clone().unwrap();
		literal.name.as_str().xpect_eq("Name");
		matches!(literal.fields, NamedFields::Tuple(_)).xpect_true();
		// `::`-qualified enum variant: base tag is the segment before `::`.
		let log = element("<LogLike::Message(\"hi\")/>");
		log.tag.clone().xpect_eq("LogLike".to_string());
		log.tag_literal
			.unwrap()
			.name
			.as_str()
			.xpect_eq("LogLike::Message");
		// struct form.
		let cfg = element("<Greet{name:\"world\"}/>");
		cfg.tag.clone().xpect_eq("Greet".to_string());
		matches!(cfg.tag_literal.unwrap().fields, NamedFields::Struct(_))
			.xpect_true();
		// a bare uppercase tag is not a literal, so children resolve as a component.
		let bare = element("<Sequence>x</Sequence>");
		bare.tag.clone().xpect_eq("Sequence".to_string());
		bare.tag_literal.xpect_none();
		// a lowercase tag is never a tag-position literal.
		element("<div/>").tag_literal.xpect_none();
	}

	#[crate::test]
	fn comment_and_doctype() {
		let nodes = BsxNode::parse_document(
			"<!DOCTYPE html><!-- hi -->",
			&BsxParseConfig::bsx(),
		)
		.unwrap();
		nodes[0].clone().xpect_eq(BsxNode::Doctype("html".into()));
		nodes[1].clone().xpect_eq(BsxNode::Comment(" hi ".into()));
	}

	#[crate::test]
	fn html_mode_rejects_braces() {
		BsxNode::parse_document("<div {Foo}/>", &BsxParseConfig::html())
			.xpect_err();
	}

	#[crate::test]
	fn html_mode_rejects_bx() {
		BsxNode::parse_document(
			"<div bx:scope=\"x\"/>",
			&BsxParseConfig::html(),
		)
		.xpect_err();
	}

	/// XML keeps every character as written: whitespace between elements,
	/// references decoded in text and attributes, a literal line break in an
	/// attribute normalized to a space while a referenced one is kept, no
	/// void element, and CDATA and processing instructions as nodes.
	#[crate::test]
	fn xml_mode_reads_as_written() {
		let nodes = BsxNode::parse_document(
			"\u{FEFF}<?xml version=\"1.0\"?>\r\n<w:p a=\"x&#xA;y\" b=\"x\ny\" w14.c=\"1\">\n\t<br>one &amp; <Two/></br>\n<![CDATA[a < b]]></w:p>",
			&BsxParseConfig::xml(),
		)
		.unwrap();
		nodes[0].clone().xpect_eq(BsxNode::ProcessingInstruction(
			"xml version=\"1.0\"".into(),
		));
		nodes[1].clone().xpect_eq(BsxNode::Text("\r\n".into()));
		let BsxNode::Element(paragraph) = &nodes[2] else {
			panic!("expected w:p");
		};
		paragraph.tag.clone().xpect_eq("w:p".to_string());
		paragraph.attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("x\ny".into()));
		paragraph.attributes[1]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("x y".into()));
		paragraph.attributes[2]
			.key
			.clone()
			.xpect_eq("w14.c".to_string());
		paragraph.children[0]
			.clone()
			.xpect_eq(BsxNode::Text("\n\t".into()));
		let BsxNode::Element(br) = &paragraph.children[1] else {
			panic!("expected br");
		};
		// `br` is no void element in xml, so it holds what it was written with
		br.children[0]
			.clone()
			.xpect_eq(BsxNode::Text("one & ".into()));
		paragraph.children[3]
			.clone()
			.xpect_eq(BsxNode::CData("a < b".into()));
	}

	/// XML reads none of the BSX surface: a spread, an unquoted value and a `bx:` directive are refused, while a brace in text is the
	/// text XML says it is.
	#[crate::test]
	fn xml_mode_refuses_the_bsx_surface() {
		let refused = |source: &str| {
			BsxNode::parse_document(source, &BsxParseConfig::xml())
				.unwrap_err()
				.to_string()
		};
		refused("<a {Foo}/>").xpect_contains("spreads require bsx");
		refused("<a b={1}/>").xpect_contains("quoted value in Xml mode");
		refused("<a b=c/>").xpect_contains("quoted value in Xml mode");
		refused("<a bx:scope=\"x\"/>").xpect_contains("directives require bsx");
		BsxElement::parse_xml("<a>{x} y</a>")
			.unwrap()
			.text()
			.xpect_eq("{x} y");
	}

	#[crate::test]
	fn xml_mode_refuses_malformed_closes() {
		BsxNode::parse_document("<a><b></a>", &BsxParseConfig::xml())
			.unwrap_err()
			.to_string()
			.xpect_contains("`<b>` is never closed");
		BsxNode::parse_document("<a>", &BsxParseConfig::xml())
			.unwrap_err()
			.to_string()
			.xpect_contains("never closed");
		BsxNode::parse_document("<a/></b>", &BsxParseConfig::xml()).xpect_err();
	}

	/// BSX refuses a tag closed by nothing and one closing nothing, at the
	/// line to mend.
	///
	/// REGRESSION: a missing `</p>` moved the next page into the one before,
	/// and `</Ruter>` closed a `<Router>`, both without a word.
	#[crate::test]
	fn bsx_mode_pairs_its_tags() {
		let refused = |source: &str| {
			let (offset, error) = SourceError::split(
				BsxNode::parse_document(source, &BsxParseConfig::bsx())
					.unwrap_err(),
			);
			let line =
				source[..offset.unwrap() as usize].matches('\n').count() + 1;
			(line, error.to_string())
		};
		// the line of the paragraph, not of the route's end
		let (line, message) = refused(
			"<Router>\n<Route>\n<p>front\n</Route>\n<Route>\n<p>next</p>\n</Route>\n</Router>",
		);
		line.xpect_eq(3);
		message
			.xpect_contains("`<p>` is never closed: `</Route>` closes a tag");
		let (line, message) = refused("<Router>\n<Route/>\n</Ruter>");
		line.xpect_eq(3);
		message.xpect_contains("`</Ruter>` closes no open tag");
		refused("<a>\n<p>\n</a>").0.xpect_eq(2);
		refused("<a/>\n<script>\nlet a = 1;\n").0.xpect_eq(2);
		let (line, message) = refused("<a/>\n</b>\n<c/>");
		line.xpect_eq(2);
		message.xpect_contains("`</b>` closes no open tag");
		// a void element holds nothing, so nothing closes it
		refused("<div>\n<input></input>\n</div>").0.xpect_eq(2);
		refused("<a>\n</a\n<b/>").0.xpect_eq(2);
		// REGRESSION: a comment left open took the rest of the document
		let (line, message) = refused("<a>\n<!-- note\n<b/>\n</a>");
		line.xpect_eq(2);
		message.xpect_contains("`<!--` is never closed: write its `-->`");
		refused("<a/>\n<!DOCTYPE html\n").0.xpect_eq(2);
		// what pairs still reads, a literal closed by its type's name
		BsxNode::parse_document(
			"<p>a<br>b</p><LogLike::Message(\"hi\")>c</LogLike>",
			&BsxParseConfig::bsx(),
		)
		.unwrap()
		.len()
		.xpect_eq(2);
	}

	/// HTML leaves a closing tag out, and any one closes whatever is open.
	#[crate::test]
	fn html_mode_leaves_closes_out() {
		let count = |source: &str| {
			BsxNode::parse_document(source, &BsxParseConfig::html())
				.unwrap()
				.len()
		};
		count("<p>one").xpect_eq(1);
		count("<div><p>one</div>").xpect_eq(1);
		count("<div>one</dvi><p>two").xpect_eq(2);
		count("<p>one</p><!-- two <p>").xpect_eq(2);
	}

	/// HTML decodes an attribute's references, so a renderer escaping it on
	/// the way out round-trips it.
	#[crate::test]
	fn html_mode_decodes_attributes() {
		let nodes = BsxNode::parse_document(
			"<a href=\"?a=1&amp;b=2\">x</a>",
			&BsxParseConfig::html(),
		)
		.unwrap();
		let BsxNode::Element(link) = &nodes[0] else {
			panic!("expected a");
		};
		link.attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("?a=1&b=2".into()));
	}

	/// HTML allows an unquoted attribute value, which a minified page writes
	/// throughout, ie `<meta charset=utf8>`; XML does not.
	///
	/// REGRESSION: a shared asset, a minified html page under `site/assets`,
	/// failed the site's compile once `assets/` became files of its package.
	#[crate::test]
	fn html_mode_reads_unquoted_values() {
		let nodes = BsxNode::parse_document(
			"<meta charset=utf8><a href=?a=1&amp;b=2 title=x>y</a>",
			&BsxParseConfig::html(),
		)
		.unwrap();
		let BsxNode::Element(meta) = &nodes[0] else {
			panic!("expected meta");
		};
		meta.attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("utf8".into()));
		let BsxNode::Element(link) = &nodes[1] else {
			panic!("expected a");
		};
		link.attributes
			.iter()
			.map(|attr| attr.value.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				AttrValue::Str("?a=1&b=2".into()),
				AttrValue::Str("x".into()),
			]);
		BsxNode::parse_document("<a b=c/>", &BsxParseConfig::xml())
			.unwrap_err()
			.to_string()
			.xpect_contains("requires a quoted value");
	}

	/// An unquoted BSX value is always an expression, so one that is not
	/// is refused whole rather than truncated to the part that parses.
	///
	/// REGRESSION: `charset=utf-8` read as `utf`, `width=device-width` as
	/// `device`.
	#[crate::test]
	fn bsx_unquoted_values_are_expressions() {
		let refused = |source: &str| {
			BsxNode::parse_document(source, &BsxParseConfig::bsx())
				.unwrap_err()
				.to_string()
		};
		refused("<meta charset=utf-8>").xpect_contains("unexpected `-8`");
		refused("<div width=device-width/>")
			.xpect_contains("unexpected `-width`");
		let nodes = BsxNode::parse_document(
			"<Foo tabindex=-1 align=Center/>",
			&BsxParseConfig::bsx(),
		)
		.unwrap();
		let BsxNode::Element(foo) = &nodes[0] else {
			panic!("expected Foo");
		};
		foo.attributes
			.iter()
			.all(|attribute| matches!(attribute.value, AttrValue::Expr(_)))
			.xpect_true();
	}

	/// The value of the one attribute of the one element of `source`, or the
	/// parse error.
	fn read_value(source: &str) -> Result<AttrValue> {
		let nodes = BsxNode::parse_document(source, &BsxParseConfig::bsx())?;
		let BsxNode::Element(element) = &nodes[0] else {
			panic!("expected an element");
		};
		element.attributes[0].value.clone().xok()
	}

	/// The value `source`'s value expression reads as.
	fn expr(source: &str) -> AttrValue {
		AttrValue::Expr(ValueExpr::parse_str(source).unwrap())
	}

	/// A value reads as one balanced value: whitespace, `>` and `/>` inside a
	/// bracket or a string are its own, and outside them end it.
	#[crate::test]
	fn values_read_balanced() {
		read_value(r#"<a tags=["web ui", "atproto"]/>"#)
			.unwrap()
			.xpect_eq(expr(r#"["web ui", "atproto"]"#));
		read_value(r#"<a filter=GlobFilter{exclude: ["blog/**", "a b"]}/>"#)
			.unwrap()
			.xpect_eq(expr(r#"GlobFilter{exclude: ["blog/**", "a b"]}"#));
		read_value(r#"<a fill=Rgb(1, 2, 3)>x</a>"#)
			.unwrap()
			.xpect_eq(expr("Rgb(1, 2, 3)"));
		read_value(r#"<a tags=["<b/>", "c>d", "e\"/>"]/>"#)
			.unwrap()
			.xpect_eq(expr(r#"["<b/>", "c>d", "e\"/>"]"#));
		// an address reads on past a `/`, ending at the `/>`
		read_value("<input value=$entity:slider/Slider.value/>")
			.unwrap()
			.xpect_eq(expr("$entity:slider/Slider.value"));
	}

	/// An unbalanced value is refused at its attribute, naming the bracket
	/// it leaves open.
	#[crate::test]
	fn an_unbalanced_value_is_refused() {
		let refused = |source: &str| {
			let (offset, error) =
				SourceError::split(read_value(source).unwrap_err());
			(offset, error.to_string())
		};
		let (offset, message) = refused(r#"<a tags=["a", "b"/>"#);
		offset.xpect_eq(Some(3));
		message.xpect_contains("leaves `[` open");
		refused("<a fill=Rgb(1, 2]/>")
			.1
			.xpect_contains("`]` closes the `(`");
	}

	/// A value is never braced: a `{..}` after `=` is a struct, and braces
	/// around another value are refused naming the spelling to write.
	#[crate::test]
	fn a_braced_value_is_refused() {
		let refused =
			|source: &str| read_value(source).unwrap_err().to_string();
		refused("<a min={1}/>").xpect_contains("`min={1}` is `min=1`");
		refused(r#"<a tags={["a"]}/>"#)
			.xpect_contains(r#"`tags={["a"]}` is `tags=["a"]`"#);
		refused("<a value={$record:level}/>")
			.xpect_contains("`value={$record:level}` is `value=$record:level`");
		refused("<a filter={GlobFilter{exclude:[]}}/>")
			.xpect_contains("is `filter=GlobFilter{exclude:[]}`");
		refused(r#"<a props={{title:"Hi"}}/>"#)
			.xpect_contains(r#"is `props={title:"Hi"}`"#);
		read_value(r#"<a props={title:"Hi", tags:["a b"]}/>"#)
			.unwrap()
			.xpect_eq(expr(r#"{title:"Hi", tags:["a b"]}"#));
		// a struct that is no wrapped value keeps the grammar's own error
		refused("<a props={a:1,:2}/>").xpect_contains("struct field name");
		// a quoted key makes a struct as any other does
		read_value(r#"<a props={"a/b":1}/>"#)
			.unwrap()
			.xpect_eq(expr(r#"{"a/b":1}"#));
	}

	#[crate::test]
	fn html_mode_plain_html() {
		let nodes = BsxNode::parse_document(
			"<div class=\"a\">hi</div>",
			&BsxParseConfig::html(),
		)
		.unwrap();
		let BsxNode::Element(el) = &nodes[0] else {
			panic!("expected div");
		};
		el.attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("a".to_string()));
	}

	/// No source, however it is shaped, makes the markup parser panic: it
	/// answers every string with a tree or an error, in each dialect. The
	/// generator mixes BSX tokens with arbitrary characters so the tag,
	/// attribute, value, comment and close branches are all reached.
	#[cfg(feature = "property")]
	#[crate::test]
	fn no_source_ever_panics_the_parser() -> Result<(), String> {
		use crate::testing::Arbitrary;
		use crate::testing::PropGen;
		use crate::testing::check;

		/// A string built from BSX tokens spliced with arbitrary characters.
		#[derive(Clone, Debug)]
		struct BsxSource(String);

		impl Arbitrary for BsxSource {
			fn arbitrary(source: &mut PropGen) -> Self {
				const TOKENS: &[&str] = &[
					"<",
					">",
					"</",
					"/>",
					"<!--",
					"-->",
					"<![CDATA[",
					"]]>",
					"<!DOCTYPE html>",
					"<?xml",
					"?>",
					"=",
					"\"",
					"'",
					"{",
					"}",
					"$",
					":",
					"/",
					" ",
					"\n",
					"div",
					"Foo",
					"slot",
					"script",
					"style",
					"bx:if",
					"bx:for",
					"=\"x\"",
					"$record:x",
					"{1}",
				];
				let count = source.below(24);
				let mut out = String::new();
				for _ in 0..count {
					// a quarter of the time an arbitrary char, so raw bytes mix in
					if source.ratio(1, 4) {
						out.push(char::arbitrary(source));
					} else {
						out.push_str(TOKENS[source.below(TOKENS.len())]);
					}
				}
				Self(out)
			}
			fn shrink(&self) -> Vec<Self> {
				self.0.shrink().into_iter().map(Self).collect()
			}
		}

		check(|BsxSource(source): &BsxSource| {
			for config in [
				BsxParseConfig::bsx(),
				BsxParseConfig::html(),
				BsxParseConfig::xml(),
			] {
				let _ = BsxNode::parse_document(source, &config);
			}
		})
	}

	/// Over generated bodies, none holding a close token: in a dialect that
	/// pairs its tags, a comment opened and never closed is always an error,
	/// never swallowed to the end of the file in silence. A concrete case and
	/// the lenient html reading, which reads one to the end, are covered above.
	#[cfg(feature = "property")]
	#[crate::test]
	fn no_unclosed_comment_is_ever_accepted() -> Result<(), String> {
		use crate::testing::Arbitrary;
		use crate::testing::PropGen;
		use crate::testing::check;

		/// `<!--` followed by a body with every close token removed.
		#[derive(Clone, Debug)]
		struct Unclosed(String);
		impl Arbitrary for Unclosed {
			fn arbitrary(source: &mut PropGen) -> Self {
				let mut body = String::arbitrary(source);
				// a seam can form a new close, so remove until none remains
				while body.contains("-->") {
					body = body.replace("-->", "");
				}
				Self(format!("<!--{body}"))
			}
			fn shrink(&self) -> Vec<Self> {
				self.0.shrink().into_iter().map(Self).collect()
			}
		}

		check(|Unclosed(source): &Unclosed| {
			BsxNode::parse_document(source, &BsxParseConfig::bsx()).xpect_err();
		})
	}
}
