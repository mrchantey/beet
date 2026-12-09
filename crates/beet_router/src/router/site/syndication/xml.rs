//! XML element serialization for syndication documents.
//!
//! Text uses [`html_ext::escape_xml_text`], shared with the other XML writers.

use beet_core::prelude::*;


/// An `<{name}>{escaped value}</{name}>` element, indented by `indent` tabs and
/// newline-terminated.
pub(crate) fn element(indent: usize, name: &str, value: &str) -> String {
	format!(
		"{}<{name}>{}</{name}>\n",
		"\t".repeat(indent),
		html_ext::escape_xml_text(value)
	)
}

/// [`element`] for an optional value: nothing at all when it is `None`, rather
/// than an empty element a reader would have to interpret.
pub(crate) fn element_opt(
	indent: usize,
	name: &str,
	value: Option<impl AsRef<str>>,
) -> String {
	value
		.map(|value| element(indent, name, value.as_ref()))
		.unwrap_or_default()
}

/// The XML declaration every syndication document opens with.
pub(crate) const PROLOG: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn writes_escaped_text() {
		element(0, "title", "Tom & Jerry's <b>\"show\"</b> \u{2013}").xpect_eq(
			"<title>Tom &amp; Jerry's &lt;b&gt;\"show\"&lt;/b&gt; \u{2013}</title>\n",
		);
	}

	#[beet_core::test]
	fn writes_elements() {
		element(1, "loc", "https://beetmania.beet.org/a&b").xpect_eq(
			"\t<loc>https://beetmania.beet.org/a&amp;b</loc>\n".to_string(),
		);
		element_opt(2, "author", None::<&str>).xpect_eq(String::new());
		element_opt(0, "author", Some("Pete"))
			.xpect_eq("<author>Pete</author>\n".to_string());
	}
}
