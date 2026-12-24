//! HTML's own vocabulary, shared by what reads markup and what writes it: the
//! element kinds, and the conversion both ways between character references
//! and their characters, covering the most common typographic and structural
//! entities from the W3C reference. XML writers share [`escape_xml_text`] and
//! [`escape_xml_attribute`], which do not emit HTML-only named entities.

use crate::prelude::*;

/// The HTML block-level element names, the single list shared by everything that
/// distinguishes block from inline elements for whitespace and layout decisions
/// (renderers, the markdown tree builder, …).
pub const BLOCK_ELEMENTS: &[&str] = &[
	"address",
	"article",
	"aside",
	"blockquote",
	"details",
	"dialog",
	"dd",
	"div",
	"dl",
	"dt",
	"fieldset",
	"figcaption",
	"figure",
	"footer",
	"form",
	"h1",
	"h2",
	"h3",
	"h4",
	"h5",
	"h6",
	"header",
	"hgroup",
	"hr",
	"li",
	"main",
	"nav",
	"ol",
	"p",
	"pre",
	"search",
	"section",
	"table",
	"ul",
];

/// Whether `name` is an HTML block-level element (case-insensitive), per
/// [`BLOCK_ELEMENTS`].
pub fn is_block_element(name: &str) -> bool {
	BLOCK_ELEMENTS
		.iter()
		.any(|el| el.eq_ignore_ascii_case(name))
}

/// The HTML void element names, those without a closing tag.
pub const VOID_ELEMENTS: &[&str] = &[
	"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
	"param", "source", "track", "wbr",
];

/// The HTML raw text element names, whose children are never escaped.
pub const RAW_TEXT_ELEMENTS: &[&str] = &["script", "style"];

/// `names` as an owned list, for a renderer or parser that stores an
/// overridable one, ie `element_names(VOID_ELEMENTS)`.
pub fn element_names(names: &[&'static str]) -> Vec<SmolStr> {
	names.iter().copied().map(SmolStr::new_static).collect()
}

/// The class of the wrapper every table sits in, the block that scrolls it
/// sideways on a narrow screen.
pub const TABLE_SCROLL_CLASS: &str = "table-scroll";

/// The attribute holding a table cell's formula, or on a `col` its column's.
pub const FORMULA_ATTRIBUTE: &str = "data-formula";

/// Whether a table cell written as `source` is a formula, an `=` then the
/// start of an expression, so `=`, `==` and `=>` stay the operators they are.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::is_formula("=Price * Qty").xpect_true();
/// html_ext::is_formula("= sum(Cost)").xpect_true();
/// html_ext::is_formula("==").xpect_false();
/// html_ext::is_formula("a = b").xpect_false();
/// ```
pub fn is_formula(source: &str) -> bool {
	source
		.trim_start()
		.strip_prefix('=')
		.and_then(|expr| expr.trim_start().chars().next())
		.is_some_and(|start| {
			start.is_alphanumeric()
				|| matches!(
					start,
					'_' | '$' | '(' | '[' | '"' | '\'' | '.' | '+' | '-'
				)
		})
}

/// The formula a [`FORMULA_ATTRIBUTE`] holds as a person types it into its
/// cell, the `=` an attribute may leave out put before it.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::typed_formula("Price * Qty").xpect_eq("=Price * Qty");
/// html_ext::typed_formula("=Price * Qty").xpect_eq("=Price * Qty");
/// ```
pub fn typed_formula(source: &str) -> SmolStr {
	match source.trim_start().starts_with('=') {
		true => source.into(),
		false => format!("={source}").into(),
	}
}

/// Entity pairs as `(html_entity, character)`.
const HTML_ENTITY_PAIRS: &[(&str, &str)] = &[
	// Structural / required escapes
	("&amp;", "&"),
	("&lt;", "<"),
	("&gt;", ">"),
	("&quot;", "\""),
	("&apos;", "'"),
	// Non-breaking and special spaces
	("&nbsp;", "\u{00A0}"),
	("&ensp;", "\u{2002}"),
	("&emsp;", "\u{2003}"),
	("&thinsp;", "\u{2009}"),
	// Dashes
	("&ndash;", "\u{2013}"),
	("&mdash;", "\u{2014}"),
	// Quotation marks
	("&lsquo;", "\u{2018}"),
	("&rsquo;", "\u{2019}"),
	("&ldquo;", "\u{201C}"),
	("&rdquo;", "\u{201D}"),
	("&sbquo;", "\u{201A}"),
	("&bdquo;", "\u{201E}"),
	("&laquo;", "\u{00AB}"),
	("&raquo;", "\u{00BB}"),
	("&lsaquo;", "\u{2039}"),
	("&rsaquo;", "\u{203A}"),
	// Punctuation and symbols
	("&hellip;", "\u{2026}"),
	("&middot;", "\u{00B7}"),
	("&bull;", "\u{2022}"),
	("&prime;", "\u{2032}"),
	("&Prime;", "\u{2033}"),
	("&sect;", "\u{00A7}"),
	("&para;", "\u{00B6}"),
	("&dagger;", "\u{2020}"),
	("&Dagger;", "\u{2021}"),
	// Currency
	("&cent;", "\u{00A2}"),
	("&pound;", "\u{00A3}"),
	("&yen;", "\u{00A5}"),
	("&euro;", "\u{20AC}"),
	("&curren;", "\u{00A4}"),
	// Math and miscellaneous
	("&times;", "\u{00D7}"),
	("&divide;", "\u{00F7}"),
	("&plusmn;", "\u{00B1}"),
	("&deg;", "\u{00B0}"),
	("&micro;", "\u{00B5}"),
	("&frac12;", "\u{00BD}"),
	("&frac14;", "\u{00BC}"),
	("&frac34;", "\u{00BE}"),
	("&copy;", "\u{00A9}"),
	("&reg;", "\u{00AE}"),
	("&trade;", "\u{2122}"),
];

/// Look up the character replacement for an HTML entity.
fn unescape_entity(entity: &str) -> Option<&'static str> {
	HTML_ENTITY_PAIRS
		.iter()
		.find(|(ent, _)| *ent == entity)
		.map(|(_, ch)| *ch)
}

/// Look up the HTML entity for a character.
fn escape_char(ch: &str) -> Option<&'static str> {
	HTML_ENTITY_PAIRS
		.iter()
		.find(|(_, c)| *c == ch)
		.map(|(ent, _)| *ent)
}

/// Replace HTML entities with their corresponding characters.
pub fn unescape_text(input: &str) -> String {
	let mut result = String::with_capacity(input.len());
	let mut remaining = input;

	while let Some(amp_pos) = remaining.find('&') {
		// Copy everything before the `&`.
		result.push_str(&remaining[..amp_pos]);
		remaining = &remaining[amp_pos..];

		// Look for the closing `;`.
		if let Some(semi_pos) = remaining.find(';') {
			let entity = &remaining[..=semi_pos];
			if let Some(replacement) = unescape_entity(entity) {
				result.push_str(replacement);
				remaining = &remaining[semi_pos + 1..];
			} else {
				// Unrecognized entity, copy the `&` literally and continue.
				result.push('&');
				remaining = &remaining[1..];
			}
		} else {
			// No closing `;` found, copy the rest literally.
			result.push_str(remaining);
			return result;
		}
	}

	result.push_str(remaining);
	result
}

/// Replaces special characters with their HTML entity equivalents.
///
/// Unlike [`escape_xml_text`], also escapes quotes and emits HTML-only named
/// entities for typographic characters.
pub fn escape_text(input: &str) -> String {
	let mut result = String::with_capacity(input.len());

	for ch in input.chars() {
		let mut buf = [0u8; 4];
		let ch_str = ch.encode_utf8(&mut buf);
		if let Some(entity) = escape_char(ch_str) {
			result.push_str(entity);
		} else {
			result.push(ch);
		}
	}

	result
}

/// Escapes `&`, `<` and `>` in XML character data.
///
/// Unlike [`escape_text`], leaves quotes and typographic characters untouched.
pub fn escape_xml_text(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	for char in text.chars() {
		match char {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			char => out.push(char),
		}
	}
	out
}

/// Escapes a value for a double-quoted XML attribute.
///
/// Escapes `&`, `<` and `"`, and writes tabs, newlines and carriage returns as
/// character references so XML attribute normalization preserves them.
/// Unlike [`escape_attribute`], leaves apostrophes untouched.
///
/// # Examples
///
/// ```
/// use beet_core::prelude::*;
///
/// html_ext::escape_xml_attribute("a & b\nc")
///     .xpect_eq("a &amp; b&#xA;c");
/// ```
pub fn escape_xml_attribute(value: &str) -> String {
	let mut out = String::with_capacity(value.len());
	for char in value.chars() {
		match char {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'"' => out.push_str("&quot;"),
			'\t' => out.push_str("&#x9;"),
			'\n' => out.push_str("&#xA;"),
			'\r' => out.push_str("&#xD;"),
			char => out.push(char),
		}
	}
	out
}

/// Escapes `&`, `"` and `'` in HTML attribute values.
///
/// Unlike [`escape_xml_attribute`], leaves angle brackets and whitespace
/// untouched. Typographic characters are also written as themselves.
pub fn escape_attribute(input: &str) -> String {
	let mut result = String::with_capacity(input.len());
	for ch in input.chars() {
		match ch {
			'&' => result.push_str("&amp;"),
			'"' => result.push_str("&quot;"),
			'\'' => result.push_str("&apos;"),
			other => result.push(other),
		}
	}
	result
}

/// Decode the standard XML/HTML named character references plus numeric
/// (`&#NN;` / `&#xHH;`) references in prose text. An unrecognized `&name;` is
/// left verbatim, matching lenient HTML behavior.
pub fn decode_references(input: &str) -> String {
	// fast path: no references present.
	if !input.contains('&') {
		return input.to_string();
	}
	let mut out = String::with_capacity(input.len());
	let mut rest = input;
	while let Some(amp) = rest.find('&') {
		out.push_str(&rest[..amp]);
		rest = &rest[amp..];
		match rest.find(';') {
			Some(semi) => {
				let entity = &rest[..=semi];
				match decode_reference(&entity[1..entity.len() - 1]) {
					Some(decoded) => out.push_str(&decoded),
					// unknown reference: keep it verbatim.
					None => out.push_str(entity),
				}
				rest = &rest[semi + 1..];
			}
			// no closing `;`: copy the remainder literally.
			None => {
				out.push_str(rest);
				return out;
			}
		}
	}
	out.push_str(rest);
	out
}

/// Decode one reference body (the text between `&` and `;`), or `None` if unknown.
fn decode_reference(body: &str) -> Option<String> {
	// numeric references: `&#NN;` (decimal) and `&#xHH;` (hex).
	if let Some(num) = body.strip_prefix('#') {
		let code = match num.strip_prefix(['x', 'X']) {
			Some(hex) => u32::from_str_radix(hex, 16).ok()?,
			None => num.parse::<u32>().ok()?,
		};
		return char::from_u32(code).map(String::from);
	}
	// the structural XML5 named references, the ones the round-trip relies on.
	let ch = match body {
		"amp" => '&',
		"lt" => '<',
		"gt" => '>',
		"quot" => '"',
		"apos" => '\'',
		"nbsp" => '\u{00A0}',
		_ => return None,
	};
	Some(String::from(ch))
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn escape_structural_chars() {
		escape_text("<div class=\"foo\">")
			.xpect_eq("&lt;div class=&quot;foo&quot;&gt;".to_string());
	}

	#[crate::test]
	fn escape_ampersand() {
		escape_text("a & b").xpect_eq("a &amp; b".to_string());
	}

	#[crate::test]
	fn escape_no_special() {
		escape_text("hello world").xpect_eq("hello world".to_string());
	}

	#[crate::test]
	fn escape_typographic_chars() {
		escape_text("hello \u{2014} world")
			.xpect_eq("hello &mdash; world".to_string());
	}

	#[crate::test]
	fn escape_attribute_quotes_and_ampersand() {
		escape_attribute(r#"say "hello" & 'goodbye'"#).xpect_eq(
			"say &quot;hello&quot; &amp; &apos;goodbye&apos;".to_string(),
		);
	}

	#[crate::test]
	fn escape_attribute_preserves_angle_brackets() {
		escape_attribute("<b>bold</b>").xpect_eq("<b>bold</b>".to_string());
	}

	/// The unescape half rides the markdown parser's feature, like the
	/// functions it exercises.
	mod unescape {
		use super::super::*;

		#[crate::test]
		fn structural_entities() {
			unescape_text("&lt;div class=&quot;foo&quot;&gt;")
				.xpect_eq("<div class=\"foo\">".to_string());
		}

		#[crate::test]
		fn typographic_entities() {
			unescape_text("&ldquo;hello&rdquo; &mdash; world")
				.xpect_eq("\u{201C}hello\u{201D} \u{2014} world".to_string());
		}

		#[crate::test]
		fn preserves_unknown_entities() {
			unescape_text("&unknownentity; text")
				.xpect_eq("&unknownentity; text".to_string());
		}

		#[crate::test]
		fn bare_ampersand() {
			unescape_text("AT&T").xpect_eq("AT&T".to_string());
		}

		#[crate::test]
		fn empty() { unescape_text("").xpect_eq("".to_string()); }

		#[crate::test]
		fn roundtrip_escape_unescape() {
			let original = "<p>\"Hello\" & 'goodbye' \u{2014} world</p>";
			let escaped = escape_text(original);
			unescape_text(&escaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn roundtrip_unescape_escape() {
			let original = "&lt;p&gt;&quot;Hello&quot; &amp; &apos;goodbye&apos; &mdash; world&lt;/p&gt;";
			let unescaped = unescape_text(original);
			escape_text(&unescaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn attribute_structural() {
			unescape_text("&quot;hello&quot; &amp; &apos;world&apos;")
				.xpect_eq("\"hello\" & 'world'".to_string());
		}

		#[crate::test]
		fn roundtrip_attribute_escape_unescape() {
			let original = r#"font-family: "Helvetica" & 'Arial'"#;
			let escaped = escape_attribute(original);
			unescape_text(&escaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn double_escaped_ampersand() {
			unescape_text("&amp;amp;").xpect_eq("&amp;".to_string());
		}
	}

	#[crate::test]
	fn escapes_xml_text() {
		escape_xml_text("<a & b> \"'\t\n\r\u{2013}")
			.xpect_eq("&lt;a &amp; b&gt; \"'\t\n\r\u{2013}");
	}

	#[crate::test]
	fn escapes_xml_attribute() {
		let value = "<a & b> \"'\t\n\r\u{2013}";
		escape_xml_attribute(value)
			.xpect_eq("&lt;a &amp; b> &quot;'&#x9;&#xA;&#xD;\u{2013}");
		decode_references(&escape_xml_attribute(value)).xpect_eq(value);
	}
}
