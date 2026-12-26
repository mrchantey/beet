//! The lenient fragment tokenizer: markup in, a flat token stream out.
//!
//! Unlike the document parser it never requires the fragment to balance, so a
//! stack-based caller (the markdown interleaving builder) can feed it one
//! `pulldown-cmark` HTML fragment at a time. It shares the cursor and the
//! attribute grammar of [`super::parse`] in the fragment's dialect, HTML for
//! markdown and BSX for mdx, so embedded markup reads as a document in that
//! dialect would.

use super::ast::*;
use super::cursor::Cursor;
use super::parse::is_tag_char;
use super::parse::parse_attributes;
use super::parse::refuse_reserved_tag;
use super::parse::take_braced;
use super::span::*;
use crate::prelude::*;
use core::ops::Range;

/// One lenient, fragment-safe markup token produced by [`BsxFragmentToken::parse_fragment`].
///
/// Unlike [`BsxNode`], a token is *flat*: an open tag and its close are separate
/// tokens, so a fragment need not balance. This is what lets a stack-based caller
/// (the markdown interleaving builder) feed BSX one `pulldown-cmark` HTML
/// fragment at a time, where the open tag, the markdown between it, and the close
/// tag arrive as separate events.
///
/// Verbatim spans (tag name, text, comment, doctype, raw `{expr}`) borrow from
/// the input for zero-copy span tracking; only the resolved attribute list is
/// owned, since the value grammar produces owned literals.
#[derive(Debug, Clone, PartialEq)]
pub enum BsxFragmentToken<'a> {
	/// An opening tag with its tag name, resolved attributes, and whether it is
	/// self-closing (`<br/>`) or a void element.
	Open {
		/// The raw tag text, ie `div`, `ExampleTemplate`, `path::to::X`.
		tag: &'a str,
		/// The resolved attributes, sharing the [`AttrValue`] grammar with
		/// [`BsxElement`] so `bx:` directives and spreads resolve natively.
		attributes: Vec<BsxAttribute>,
		/// Whether the tag self-closes, so the caller emits no matching close.
		self_closing: bool,
	},
	/// A closing tag `</name>`.
	Close {
		/// The closed tag name.
		tag: &'a str,
	},
	/// Verbatim text between tags, entities undecoded (the caller decodes).
	Text(&'a str),
	/// The inner content of an `<!-- .. -->` comment.
	Comment(&'a str),
	/// The value of a `<!DOCTYPE ..>`, the `DOCTYPE` keyword stripped.
	Doctype(&'a str),
	/// The raw inner text of an `{expr}` block, in BSX text.
	Expr(&'a str),
}

/// Configuration for [`BsxFragmentToken::parse_fragment`]: the dialect
/// embedded markup is read in, `<script>`/`<style>` raw text, and `{{expr}}`
/// inside that raw text.
#[derive(Debug, Clone)]
pub struct BsxFragmentConfig {
	/// The dialect attributes and text are read in: HTML by default, as
	/// markdown embeds it, or BSX, as mdx does, whose text splits out
	/// `{expr}` blocks and whose attributes are the value grammar.
	pub markup: BsxParseConfig,
	/// Whether `{{expr}}` blocks inside raw-text elements are split out.
	pub raw_text_expressions: bool,
	/// Element names whose content is raw text, ie `script`, `style`.
	pub raw_text_elements: Vec<SmolStr>,
	/// Element names whose content is raw character data, ie `textarea`, `title`.
	pub raw_character_data_elements: Vec<SmolStr>,
}

impl Default for BsxFragmentConfig {
	fn default() -> Self {
		Self {
			markup: BsxParseConfig::html(),
			raw_text_expressions: false,
			raw_text_elements: vec!["script".into(), "style".into()],
			raw_character_data_elements: vec![
				"textarea".into(),
				"title".into(),
			],
		}
	}
}

impl BsxFragmentConfig {
	/// Whether `name` is a raw-text or raw-character-data element.
	fn is_raw_text_element(&self, name: &str) -> bool {
		let matches = |list: &[SmolStr]| {
			list.iter().any(|el| el.eq_ignore_ascii_case(name))
		};
		matches(&self.raw_text_elements)
			|| matches(&self.raw_character_data_elements)
	}
}

impl<'a> BsxFragmentToken<'a> {
	/// Tokenize a markup fragment leniently into a flat [`BsxFragmentToken`] stream.
	///
	/// This is the fragment-level entry the markdown builder drives instead of its
	/// own HTML tokenizer: it reuses the BSX cursor, attribute parser, and value
	/// grammar, so embedded markup resolves through the one parser. It never
	/// requires the fragment to balance, a lone `<span>` or a lone `</span>` each
	/// produce a single token, because `pulldown-cmark` splits a tag and its close
	/// across separate events. It is no_std-clean (allocates only the attribute
	/// list, borrows every verbatim span from `source`).
	///
	/// The fragment is the `range` of `source`, its document, which every
	/// span and every error's place count in.
	pub fn parse_fragment(
		source: &'a str,
		range: Range<usize>,
		config: &BsxFragmentConfig,
	) -> Result<Vec<Spanned<BsxFragmentToken<'a>>>> {
		Cursor::within(source, range)
			.read(|cursor| Self::parse_tokens(cursor, config))
	}

	fn parse_tokens(
		cursor: &mut Cursor<'a>,
		config: &BsxFragmentConfig,
	) -> Result<Vec<Spanned<BsxFragmentToken<'a>>>> {
		let mut tokens = Vec::new();
		while !cursor.is_eof() {
			let start = cursor.offset();
			let token = parse_fragment_token(cursor, config)?;
			let Some(token) = token else { continue };
			let token = Spanned::new(token, cursor.span(start));
			// after an open tag for a raw-text element, take its content verbatim up
			// to the matching close tag, so `<` inside `<script>` is not misparsed.
			if let BsxFragmentToken::Open {
				tag,
				self_closing: false,
				..
			} = &token.value
			{
				if config.is_raw_text_element(tag) {
					let tag = *tag;
					tokens.push(token);
					parse_raw_text(cursor, tag, config, &mut tokens);
					continue;
				}
			}
			tokens.push(token);
		}
		Ok(tokens)
	}
}

/// Parse one fragment token, or `None` for a stray char that was skipped.
fn parse_fragment_token<'a>(
	cursor: &mut Cursor<'a>,
	config: &BsxFragmentConfig,
) -> Result<Option<BsxFragmentToken<'a>>> {
	if cursor.starts_with("<!--") {
		cursor.eat("<!--");
		let content = cursor.take_until("-->");
		cursor.eat("-->");
		return Ok(Some(BsxFragmentToken::Comment(content)));
	}
	if cursor.starts_with("<!") {
		cursor.eat("<!");
		let raw = cursor.take_until(">");
		cursor.eat(">");
		let value = raw
			.trim()
			.strip_prefix("DOCTYPE")
			.or_else(|| raw.trim().strip_prefix("doctype"))
			.map(str::trim)
			.unwrap_or(raw);
		return Ok(Some(BsxFragmentToken::Doctype(value)));
	}
	if cursor.starts_with("</") {
		cursor.eat("</");
		cursor.skip_ws();
		let tag = cursor.take_while(is_tag_char);
		cursor.skip_ws();
		cursor.eat(">");
		return Ok(Some(BsxFragmentToken::Close { tag }));
	}
	if cursor.starts_with("<") {
		return parse_fragment_open(cursor, config).map(Some);
	}
	if config.markup.is_bsx() && cursor.peek() == Some('{') {
		let inner = take_braced(cursor)?;
		return Ok(Some(BsxFragmentToken::Expr(inner.rest())));
	}
	// verbatim text up to the next `<`, and in BSX the next `{`.
	let start = cursor.offset();
	let text = cursor
		.take_while(|ch| ch != '<' && !(config.markup.is_bsx() && ch == '{'));
	if text.is_empty() {
		// a stray char (eg a `<` not starting a valid tag): consume it as text so
		// the loop advances, matching lenient HTML.
		if !cursor.is_eof() {
			cursor.bump();
		}
		let consumed = cursor.slice(start, cursor.offset());
		return Ok(
			(!consumed.is_empty()).then_some(BsxFragmentToken::Text(consumed))
		);
	}
	Ok(Some(BsxFragmentToken::Text(text)))
}

/// Parse an opening tag into a fragment token, its attributes read as the
/// document parser reads them in the fragment's dialect.
fn parse_fragment_open<'a>(
	cursor: &mut Cursor<'a>,
	config: &BsxFragmentConfig,
) -> Result<BsxFragmentToken<'a>> {
	cursor.eat("<");
	cursor.skip_ws();
	let tag = cursor.take_while(is_tag_char);
	if tag.is_empty() {
		bevybail!("expected a tag name after `<`");
	}
	if config.markup.is_bsx() {
		refuse_reserved_tag(tag)?;
	}
	let attributes = parse_attributes(cursor, &config.markup)?;
	cursor.skip_ws();
	// a `<br/>` self-closes; otherwise consume `>` and let the caller treat void
	// elements (`<br>`) as self-closing too, matching the document parser.
	let self_closing = if cursor.eat("/>") {
		true
	} else {
		cursor.eat(">");
		html_ext::VOID_ELEMENTS.contains(&tag)
	};
	Ok(BsxFragmentToken::Open {
		tag,
		attributes,
		self_closing,
	})
}

/// Take raw text up to the matching `</tag>`, splitting `{{expr}}` blocks when
/// enabled, appending tokens (but not the close tag, which the next loop emits).
fn parse_raw_text<'a>(
	cursor: &mut Cursor<'a>,
	tag: &str,
	config: &BsxFragmentConfig,
	tokens: &mut Vec<Spanned<BsxFragmentToken<'a>>>,
) {
	let spanned = |token: BsxFragmentToken<'a>, start: usize, end: usize| {
		Spanned::new(token, start..end)
	};
	let mut text_start = cursor.offset();
	while !cursor.is_eof() {
		if starts_with_close_tag(cursor.rest(), tag) {
			break;
		}
		if config.raw_text_expressions && cursor.starts_with("{{") {
			let run = cursor.slice(text_start, cursor.offset());
			if !run.is_empty() {
				tokens.push(spanned(
					BsxFragmentToken::Text(run),
					text_start,
					cursor.offset(),
				));
			}
			cursor.eat("{{");
			let expr_start = cursor.offset();
			let expr = cursor.take_until("}}");
			tokens.push(spanned(
				BsxFragmentToken::Expr(expr),
				expr_start,
				cursor.offset(),
			));
			cursor.eat("}}");
			text_start = cursor.offset();
			continue;
		}
		cursor.bump();
	}
	let run = cursor.slice(text_start, cursor.offset());
	if !run.is_empty() {
		tokens.push(spanned(
			BsxFragmentToken::Text(run),
			text_start,
			cursor.offset(),
		));
	}
}

/// Whether `input` starts with a `</tag>` close tag (case-insensitive).
fn starts_with_close_tag(input: &str, tag: &str) -> bool {
	let Some(rest) = input.strip_prefix("</") else {
		return false;
	};
	let rest = rest.trim_start();
	let Some(after) = rest
		.get(..tag.len())
		.filter(|candidate| candidate.eq_ignore_ascii_case(tag))
		.map(|_| &rest[tag.len()..])
	else {
		return false;
	};
	after.is_empty()
		|| after.starts_with('>')
		|| after.starts_with(char::is_whitespace)
}
#[cfg(test)]
mod test {
	use super::*;

	/// The tokens of the whole of `source`.
	fn tokens<'a>(
		source: &'a str,
		config: &BsxFragmentConfig,
	) -> Result<Vec<BsxFragmentToken<'a>>> {
		BsxFragmentToken::parse_fragment(source, 0..source.len(), config)?
			.into_iter()
			.map(|token| token.value)
			.collect::<Vec<_>>()
			.xok()
	}

	fn fragment(source: &str) -> Vec<BsxFragmentToken<'_>> {
		tokens(source, &BsxFragmentConfig::default()).unwrap()
	}

	#[crate::test]
	fn fragment_open_close() {
		fragment("<div>hi</div>").xpect_eq(vec![
			BsxFragmentToken::Open {
				tag: "div",
				attributes: vec![],
				self_closing: false,
			},
			BsxFragmentToken::Text("hi"),
			BsxFragmentToken::Close { tag: "div" },
		]);
	}

	#[crate::test]
	fn fragment_lone_open_is_safe() {
		// the key fragment property: an unbalanced open tag is a single token, not
		// an error, so a markdown builder can pair it with a later close event.
		fragment("<span>").xpect_eq(vec![BsxFragmentToken::Open {
			tag: "span",
			attributes: vec![],
			self_closing: false,
		}]);
		fragment("</span>")
			.xpect_eq(vec![BsxFragmentToken::Close { tag: "span" }]);
	}

	#[crate::test]
	fn fragment_void_and_self_closing() {
		matches!(fragment("<br>")[0], BsxFragmentToken::Open {
			self_closing: true,
			..
		})
		.xpect_true();
		matches!(fragment("<br/>")[0], BsxFragmentToken::Open {
			self_closing: true,
			..
		})
		.xpect_true();
	}

	#[crate::test]
	fn fragment_quoted_and_flag_attrs() {
		let BsxFragmentToken::Open { attributes, .. } =
			&fragment("<iframe src=\"x\" allowfullscreen>")[0]
		else {
			panic!("expected open");
		};
		attributes[0]
			.value
			.clone()
			.xpect_eq(AttrValue::Str("x".to_string()));
		attributes[1].value.clone().xpect_eq(AttrValue::Flag);
	}

	/// The attributes of the one open tag of `source`, read in `markup`.
	fn attributes(source: &str, markup: BsxParseConfig) -> Vec<BsxAttribute> {
		let config = BsxFragmentConfig {
			markup,
			..default()
		};
		match tokens(source, &config).unwrap().remove(0) {
			BsxFragmentToken::Open { attributes, .. } => attributes,
			other => panic!("expected open, got {other:?}"),
		}
	}

	/// Markdown embeds HTML: an unquoted value is a string, a url's trailing
	/// slash its own (the `/` does not self-close the tag), and a spread or
	/// `bx:` directive is refused, since only mdx reads BSX.
	#[crate::test]
	fn markdown_reads_html() {
		attributes(
			"<Button variant=ButtonVariant::Outlined src=https://bevy.org//>",
			BsxParseConfig::html(),
		)
		.into_iter()
		.map(|attribute| attribute.value)
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			AttrValue::Str("ButtonVariant::Outlined".into()),
			AttrValue::Str("https://bevy.org//".into()),
		]);
		let refused = |source: &str| {
			tokens(source, &BsxFragmentConfig::default())
				.unwrap_err()
				.to_string()
		};
		refused("<el {ExampleComponent}>").xpect_contains("`.mdx`");
		refused(r#"<p bx:token:a=b>"#).xpect_contains("`.mdx`");
	}

	/// Mdx embeds BSX: an unquoted value is the value grammar, a spread
	/// reads, and a braced value is refused as a document refuses it.
	#[crate::test]
	fn mdx_reads_bsx() {
		let attributes = attributes(
			r#"<Rule class=["a", "b"] variant=ButtonVariant::Outlined {ExampleComponent}>"#,
			BsxParseConfig::bsx(),
		);
		attributes[0].value.clone().xpect_eq(AttrValue::Expr(
			ValueExpr::parse_str(r#"["a", "b"]"#).unwrap(),
		));
		matches!(attributes[1].value, AttrValue::Expr(_)).xpect_true();
		matches!(attributes[2].value, AttrValue::Spread(_)).xpect_true();
		let config = BsxFragmentConfig {
			markup: BsxParseConfig::bsx(),
			..default()
		};
		tokens(r#"<Rule class={["a"]}>"#, &config)
			.unwrap_err()
			.to_string()
			.xpect_contains(r#"`class={["a"]}` is `class=["a"]`"#);
	}

	#[crate::test]
	fn fragment_comment_and_doctype() {
		fragment("<!DOCTYPE html><!-- hi -->").xpect_eq(vec![
			BsxFragmentToken::Doctype("html"),
			BsxFragmentToken::Comment(" hi "),
		]);
	}

	#[crate::test]
	fn fragment_script_raw_text() {
		// `<` inside raw text is not a tag, so the script body stays one text run.
		tokens(
			"<script>let x = 1 < 2;</script>",
			&BsxFragmentConfig::default(),
		)
		.unwrap()
		.xpect_eq(vec![
			BsxFragmentToken::Open {
				tag: "script",
				attributes: vec![],
				self_closing: false,
			},
			BsxFragmentToken::Text("let x = 1 < 2;"),
			BsxFragmentToken::Close { tag: "script" },
		]);
	}

	#[crate::test]
	fn fragment_expressions() {
		let config = BsxFragmentConfig {
			markup: BsxParseConfig::bsx(),
			..default()
		};
		tokens("<p>hi {name}</p>", &config).unwrap().xpect_eq(vec![
			BsxFragmentToken::Open {
				tag: "p",
				attributes: vec![],
				self_closing: false,
			},
			BsxFragmentToken::Text("hi "),
			BsxFragmentToken::Expr("name"),
			BsxFragmentToken::Close { tag: "p" },
		]);
	}

	#[crate::test]
	fn fragment_raw_text_expressions() {
		let config = BsxFragmentConfig {
			raw_text_expressions: true,
			..Default::default()
		};
		tokens("<style>a {{x}} b</style>", &config)
			.unwrap()
			.xpect_eq(vec![
				BsxFragmentToken::Open {
					tag: "style",
					attributes: vec![],
					self_closing: false,
				},
				BsxFragmentToken::Text("a "),
				BsxFragmentToken::Expr("x"),
				BsxFragmentToken::Text(" b"),
				BsxFragmentToken::Close { tag: "style" },
			]);
	}

	/// The child nodes of a single root element parsed from `source`.
	fn children_of(source: &str) -> Vec<BsxNode> {
		let nodes =
			BsxNode::parse_document(source, &BsxParseConfig::bsx()).unwrap();
		let BsxNode::Element(element) = nodes.into_iter().next().unwrap()
		else {
			panic!("expected a root element");
		};
		element.children
	}

	#[crate::test]
	fn drops_formatting_whitespace_between_blocks() {
		// the indentation between block children is insignificant, like `rsx!` trims
		// and the browser collapses, so only the two elements survive.
		let children = children_of("<div>\n\t<h1>A</h1>\n\t<p>B</p>\n</div>");
		children.len().xpect_eq(2);
		matches!(children[0], BsxNode::Element(_)).xpect_true();
		matches!(children[1], BsxNode::Element(_)).xpect_true();
	}

	#[crate::test]
	fn keeps_significant_inline_whitespace() {
		// the whitespace separating prose from an inline link is significant, so it
		// stays (collapsing to a single space at render).
		let children =
			children_of("<p>say hi in the\n\t<a href=\"x\">Discord</a>.</p>");
		// "say hi in the…", <a>, "."
		children.len().xpect_eq(3);
		let BsxNode::Text(lead) = &children[0] else {
			panic!("expected leading text");
		};
		lead.ends_with(char::is_whitespace).xpect_true();
	}

	#[crate::test]
	fn keeps_whitespace_between_inline_tags() {
		// `<b>a</b> <i>b</i>` reads "a b": the space between two phrasing tags
		// on one line is a word break, not formatting.
		children_of("<p><b>a</b> <i>b</i></p>").len().xpect_eq(3);
		// a line break between them is formatting, as is indentation at a
		// block's edge
		children_of("<p><b>a</b>\n\t<i>b</i></p>").len().xpect_eq(2);
		children_of("<div>\n\t<a href=\"x\">A</a>\n</div>")
			.len()
			.xpect_eq(1);
	}

	#[crate::test]
	fn preserves_pre_whitespace() {
		// `<pre>` content is whitespace-significant, so its newlines/indent survive.
		let children = children_of("<pre>\n  line one\n  line two\n</pre>");
		let BsxNode::Text(text) = &children[0] else {
			panic!("expected verbatim text");
		};
		text.clone().xpect_eq("\n  line one\n  line two\n".into());
	}
}
