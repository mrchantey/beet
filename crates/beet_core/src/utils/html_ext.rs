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

/// The attribute saying an element's content is still changing, `true` while
/// it is, ie an island being fetched or an edit being written.
pub const BUSY_ATTRIBUTE: &str = "aria-busy";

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

/// Look up the HTML entity for a character.
fn escape_char(ch: &str) -> Option<&'static str> {
	HTML_ENTITY_PAIRS
		.iter()
		.find(|(_, c)| *c == ch)
		.map(|(ent, _)| *ent)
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

/// Decode the character references of `input`: those [`escape_text`] writes and
/// the numeric ones, `&#NN;` and `&#xHH;`. Any other `&` is left as it is, as
/// HTML has it.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::decode_references("it&#39;s Q&A &hellip;").xpect_eq("it's Q&A \u{2026}");
/// ```
pub fn decode_references(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	let mut rest = input;
	while let Some(start) = rest.find('&') {
		out.push_str(&rest[..start]);
		rest = &rest[start..];
		// one ends before the next `&`, so each byte is searched once
		let decoded = rest[1..].find(['&', ';']).and_then(|end| {
			let len = end + 2;
			decode_reference(&rest[..len]).map(|char| (char, len))
		});
		let (char, len) = decoded.unwrap_or(('&', 1));
		out.push(char);
		rest = &rest[len..];
	}
	out.push_str(rest);
	out
}

/// The character of a whole reference, its `&` and `;` among it, or `None` for
/// what is none.
fn decode_reference(reference: &str) -> Option<char> {
	if let Some(number) = reference.strip_prefix("&#") {
		let number = number.strip_suffix(';')?;
		return match number.strip_prefix(['x', 'X']) {
			Some(hex) => u32::from_str_radix(hex, 16),
			None => number.parse::<u32>(),
		}
		.ok()
		.and_then(char::from_u32);
	}
	HTML_ENTITY_PAIRS
		.iter()
		.find(|(entity, _)| *entity == reference)
		.and_then(|(_, char)| char.chars().next())
}

/// Whether a link to `url` would run what it holds: a `javascript:` or
/// `vbscript:` address, and a `data:` one, which may hold a document. For the
/// links of prose, whose address may yet be read as markup, so one its
/// character references spell is told too.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::is_unsafe_prose_link("Java&#x53;cript:run()").xpect_true();
/// html_ext::is_unsafe_prose_link("https://example.com/javascript:run").xpect_false();
/// ```
pub fn is_unsafe_prose_link(url: &str) -> bool {
	// the references of what is dropped or ends a scheme are no typography,
	// so none [`escape_text`] writes
	let url = decode_references(scheme_of(url))
		.replace("&colon;", ":")
		.replace("&Tab;", "")
		.replace("&NewLine;", "");
	is_script_address(&url) || has_scheme(&url, "data")
}

/// Whether `url` is a script, which runs as the page following or framing it:
/// a `javascript:` address, or the older `vbscript:`. A `data:` one is none,
/// what it holds being a file or a document of its own. A thin runtime holds
/// the same rule in script, `isScript`.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::is_script_address(" Java\tScript:run()").xpect_true();
/// html_ext::is_script_address("data:image/png;base64,iVBORw0=").xpect_false();
/// ```
pub fn is_script_address(url: &str) -> bool {
	has_scheme(url, "javascript") || has_scheme(url, "vbscript")
}

/// Whether `name` is one of html's boolean attributes, which says yes by being
/// there at all, whatever it holds: `disabled="false"` is disabled.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::is_boolean_attribute("checked").xpect_true();
/// html_ext::is_boolean_attribute("aria-checked").xpect_false();
/// ```
pub fn is_boolean_attribute(name: &str) -> bool {
	[
		"allowfullscreen",
		"async",
		"autofocus",
		"autoplay",
		"checked",
		"controls",
		"default",
		"defer",
		"disabled",
		"formnovalidate",
		"hidden",
		"inert",
		"ismap",
		"itemscope",
		"loop",
		"multiple",
		"muted",
		"nomodule",
		"novalidate",
		"open",
		"playsinline",
		"readonly",
		"required",
		"reversed",
		"selected",
	]
	.iter()
	.any(|item| name.eq_ignore_ascii_case(item))
}

/// Whether the attribute `name` of a `tag` holds an address its element or a
/// person goes to, so one that must be no script ([`is_script_address`]).
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::holds_address("a", "href").xpect_true();
/// html_ext::holds_address("a", "title").xpect_false();
/// ```
pub fn holds_address(tag: &str, name: &str) -> bool {
	let is = |name: &str, names: &[&str]| {
		names.iter().any(|item| name.eq_ignore_ascii_case(item))
	};
	is(name, &[
		"href",
		"xlink:href",
		"src",
		"data",
		"poster",
		"action",
		"formaction",
	]) || is(name, ANIMATED_ADDRESS) && is(tag, &["animate", "set"])
}

/// What an svg animation writes into the attribute it animates, a link's
/// `href` among them.
const ANIMATED_ADDRESS: &[&str] = &["to", "from", "by", "values"];

/// Whether an attribute `name` is itself a script or a document of them, whatever
/// it says: an `on*` handler, or the `srcdoc` of a frame, which is its page's own.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::holds_script("onClick").xpect_true();
/// html_ext::holds_script("open").xpect_false();
/// ```
pub fn holds_script(name: &str) -> bool {
	name.eq_ignore_ascii_case("srcdoc")
		|| name.split_at_checked(2).is_some_and(|(on, event)| {
			on.eq_ignore_ascii_case("on")
				&& !event.is_empty()
				&& event.chars().all(|char| char.is_ascii_alphanumeric())
		})
}

/// Whether a browser runs a `<script>` whose `type` is `name`, or reads by it
/// where the page's scripts come from: javascript, a module and an import map.
/// Any other is data, ie `application/ld+json`.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::script_type_runs("Module").xpect_true();
/// html_ext::script_type_runs("application/ld+json").xpect_false();
/// ```
pub fn script_type_runs(name: &str) -> bool {
	let name = name.trim().to_ascii_lowercase();
	matches!(
		name.as_str(),
		"" | "module" | "importmap" | "speculationrules"
	) || MediaType::from_content_type(&name).is_script()
}

/// Whether the attribute `name` of a `tag` would run a script for saying
/// `text`, so a renderer leaves it out: one that [is a script](holds_script), or
/// an [address](holds_address) that is.
///
/// ```
/// # use beet_core::prelude::*;
/// html_ext::attribute_runs_script("a", "href", "javascript:run()").xpect_true();
/// html_ext::attribute_runs_script("a", "title", "javascript: a history").xpect_false();
/// html_ext::attribute_runs_script("a", "onclick", "run()").xpect_true();
/// ```
pub fn attribute_runs_script(tag: &str, name: &str, text: &str) -> bool {
	holds_script(name)
		|| holds_address(tag, name)
			&& match name.eq_ignore_ascii_case("values") {
				// an animation's values are a list
				true => text.split(';').any(is_script_address),
				false => is_script_address(text),
			}
}

/// Whether `url` has `scheme`, read as a browser reads it: in any case, with
/// control characters and spaces dropped.
fn has_scheme(url: &str, scheme: &str) -> bool {
	scheme_of(url)
		.replace(|char| char <= ' ', "")
		.strip_suffix(':')
		.is_some_and(|name| name.eq_ignore_ascii_case(scheme))
}

/// `url` up to the end of its scheme, whole where it has none: a `data:`
/// address may hold a file.
fn scheme_of(url: &str) -> &str {
	url.find(':').map_or(url, |end| &url[..=end])
}

#[cfg(test)]
mod test {
	use super::*;

	/// A scheme is read as a browser reads it, however markup spells it, and
	/// no other address is taken for one.
	#[crate::test]
	fn an_address_that_runs_a_script_is_told() {
		for url in [
			"javascript:run",
			"JavaScript:run",
			"java\tscript:run",
			" \u{1}javascript\n:run",
			"javascript&#58;run",
			"&#x6A;avascript:run",
			"java&Tab;script&colon;run",
			"vbscript:run",
			"data:text/html,run",
		] {
			(url, is_unsafe_prose_link(url)).xpect_eq((url, true));
		}
		for url in [
			"",
			"#javascript:run",
			"/javascript:run",
			"javascript",
			"https://example.com/?next=javascript:run",
			"mailto:javascript@example.com",
			"at://did:plc:data/org.example.data/self",
		] {
			(url, is_unsafe_prose_link(url)).xpect_eq((url, false));
		}
	}

	/// An attribute runs a script only where it holds an address:
	/// a file held in its own is shown or saved, and words are no address.
	#[crate::test]
	fn an_attribute_runs_a_script_where_it_holds_an_address() {
		for (tag, name, text) in [
			("a", "href", "javascript:run"),
			("a", "xlink:href", "javascript:run"),
			("iframe", "src", "javascript:run"),
			("img", "src", "javascript:run"),
			("form", "action", "javascript:run"),
			("button", "formaction", "vbscript:run"),
			("object", "data", "javascript:run"),
			("set", "to", "javascript:run"),
			("animate", "values", "#beets; javascript:run"),
			("img", "onerror", ""),
			("iframe", "srcdoc", "<p>beets</p>"),
		] {
			(tag, name, attribute_runs_script(tag, name, text))
				.xpect_eq((tag, name, true));
		}
		for (tag, name, text) in [
			("a", "href", "https://example.com/beets"),
			("a", "title", "javascript: a history"),
			("a", "href", "data:image/svg+xml;base64,PHN2Zz4="),
			("img", "src", "data:image/png;base64,iVBORw0="),
			("animate", "values", "0;1;0"),
			("beet-letter", "to", "data: the farm"),
			("beet-letter", "on-farm", "run"),
			("details", "open", "javascript:run"),
		] {
			(tag, name, attribute_runs_script(tag, name, text))
				.xpect_eq((tag, name, false));
		}
	}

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

	mod decode {
		use super::super::*;

		#[crate::test]
		fn structural_entities() {
			decode_references("&lt;div class=&quot;foo&quot;&gt;")
				.xpect_eq("<div class=\"foo\">".to_string());
		}

		#[crate::test]
		fn typographic_entities() {
			decode_references("&ldquo;hello&rdquo; &mdash; world")
				.xpect_eq("\u{201C}hello\u{201D} \u{2014} world".to_string());
		}

		#[crate::test]
		fn preserves_unknown_entities() {
			decode_references("&unknownentity; text")
				.xpect_eq("&unknownentity; text".to_string());
		}

		#[crate::test]
		fn bare_ampersand() {
			decode_references("AT&T").xpect_eq("AT&T".to_string());
			// which hides no reference after it
			decode_references("AT&T it&apos;s &amp; &; &#; &#xD800;")
				.xpect_eq("AT&T it's & &; &#; &#xD800;".to_string());
		}

		#[crate::test]
		fn numeric_entities() {
			decode_references("&#39;&#x27;&#X2026;&#128512;")
				.xpect_eq("''\u{2026}\u{1F600}".to_string());
		}

		#[crate::test]
		fn empty() { decode_references("").xpect_eq("".to_string()); }

		#[crate::test]
		fn roundtrip_escape_unescape() {
			let original = "<p>\"Hello\" & 'goodbye' \u{2014} world</p>";
			let escaped = escape_text(original);
			decode_references(&escaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn roundtrip_unescape_escape() {
			let original = "&lt;p&gt;&quot;Hello&quot; &amp; &apos;goodbye&apos; &mdash; world&lt;/p&gt;";
			let unescaped = decode_references(original);
			escape_text(&unescaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn attribute_structural() {
			decode_references("&quot;hello&quot; &amp; &apos;world&apos;")
				.xpect_eq("\"hello\" & 'world'".to_string());
		}

		#[crate::test]
		fn roundtrip_attribute_escape_unescape() {
			let original = r#"font-family: "Helvetica" & 'Arial'"#;
			let escaped = escape_attribute(original);
			decode_references(&escaped).xpect_eq(original.to_string());
		}

		#[crate::test]
		fn double_escaped_ampersand() {
			decode_references("&amp;amp;").xpect_eq("&amp;".to_string());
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
