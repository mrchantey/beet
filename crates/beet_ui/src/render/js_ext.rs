//! Composing the scripts a page carries from the files they are written in.
use beet_core::prelude::*;

/// `source` without its whole-line comments and its indentation, most of what
/// a documented file weighs. A line is kept or left out and never rewritten, so
/// a file holds no literal spanning lines, and a comment after code stays.
pub fn compact(source: &str) -> String {
	let mut in_comment = false;
	source
		.lines()
		.map(str::trim)
		.filter(|line| {
			let is_comment = in_comment || line.starts_with("/*");
			in_comment = is_comment && !line.ends_with("*/");
			!is_comment && !line.is_empty() && !line.starts_with("//")
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// `text` as a literal of a script in a page, where no `<` of its own ends the
/// element.
pub fn literal(text: &str) -> String {
	format!("{text:?}").replace('<', "\\u003c")
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn keeps_code_alone() {
		compact(
			"// a file\n\n/** One\n * two. */\nconst one = {\n\ttwo, // too\n};\n\t/** Three. */\n\tone();\n",
		)
		.xpect_eq("const one = {\ntwo, // too\n};\none();");
	}
}
