//! What a field name is, the grammar request paths rely on.
//!
//! A field name, authored as a field component's `name` or a Rust field a params
//! type reflects, is snake case: a lowercase ascii letter, then lowercase
//! ascii letters and digits, words joined by single underscores.
//!
//! ```text
//! name = [a-z][a-z0-9]*(_[a-z0-9]+)*
//! ```
//!
//! So no path segment needs escaping, and neither the `:=` marker nor the `.`
//! separator can collide with a name. Its **flag spelling** is its underscores
//! as hyphens, `stem_at` as `stem-at`, the spelling every writer uses and a
//! reader accepts beside the name itself. A key the grammar does not govern,
//! a map's key or an outside schema's camel case property, is data and
//! matches only exactly.

use crate::prelude::*;

/// Whether `name` is a field name, see the [module](self) docs.
///
/// ```
/// # use beet_core::prelude::*;
/// field_name_ext::is_valid("stem_at").xpect_true();
/// field_name_ext::is_valid("tone_2").xpect_true();
/// field_name_ext::is_valid("stemAt").xpect_false();
/// field_name_ext::is_valid("stem__at").xpect_false();
/// field_name_ext::is_valid("stem-at").xpect_false();
/// ```
pub fn is_valid(name: &str) -> bool { is_valid_chars(name.chars()) }

/// [`is_valid`] over the characters of a name.
fn is_valid_chars(mut chars: impl Iterator<Item = char>) -> bool {
	if !chars.next().is_some_and(|char| char.is_ascii_lowercase()) {
		return false;
	}
	let mut after_underscore = false;
	for char in chars {
		match char {
			'_' if after_underscore => return false,
			'_' => after_underscore = true,
			'a'..='z' | '0'..='9' => after_underscore = false,
			_ => return false,
		}
	}
	!after_underscore
}

/// The nearest field name to `name`, for the refusal naming one that is not:
/// lowercased, every run of other characters an underscore, a leading digit
/// prefixed.
///
/// ```
/// # use beet_core::prelude::*;
/// field_name_ext::nearest("stemAt").xpect_eq("stem_at");
/// field_name_ext::nearest("stem--at_").xpect_eq("stem_at");
/// field_name_ext::nearest("2nd").xpect_eq("x_2nd");
/// ```
pub fn nearest(name: &str) -> String {
	let mut out = String::new();
	for char in name.chars() {
		match char {
			'a'..='z' | '0'..='9' => out.push(char),
			'A'..='Z' => {
				if !out.is_empty() && !out.ends_with('_') {
					out.push('_');
				}
				out.push(char.to_ascii_lowercase());
			}
			_ if !out.is_empty() && !out.ends_with('_') => out.push('_'),
			_ => {}
		}
	}
	let out = out.trim_end_matches('_');
	match out.chars().next() {
		Some(first) if first.is_ascii_lowercase() => out.to_string(),
		Some(_) => format!("x_{out}"),
		None => "x".to_string(),
	}
}

/// A field name as a person reads it, as a generated form labels it:
/// `on_missing` becomes `On missing`. Sentence case rather than title case,
/// because a key is a phrase (`allow additional`), not a heading, and
/// capitalizing every word reads as a menu.
pub fn humanize(key: &str) -> String {
	let spaced = key.replace(['_', '-'], " ");
	let mut chars = spaced.chars();
	match chars.next() {
		Some(first) => first.to_uppercase().chain(chars).collect(),
		None => spaced,
	}
}

/// A type's, variant's or field's name as words in a sentence, ie `NotSure`
/// and `not_sure` as `not sure`. Text that is no such name, ie one already
/// holding a space or an acronym, is returned as it is.
///
/// ```
/// # use beet_core::prelude::*;
/// field_name_ext::words("RepresentedBy").xpect_eq("represented by");
/// field_name_ext::words("said_by_both").xpect_eq("said by both");
/// field_name_ext::words("Said by Bo").xpect_eq("Said by Bo");
/// field_name_ext::words("RSVP").xpect_eq("RSVP");
/// ```
pub fn words(name: &str) -> SmolStr {
	let is_name = name.starts_with(|char: char| char.is_ascii_alphabetic())
		&& name.contains(|char: char| char.is_ascii_lowercase())
		&& name.chars().all(|char| {
			char.is_ascii_alphanumeric() || matches!(char, '_' | '-')
		});
	match is_name {
		true => nearest(name).replace('_', " ").into(),
		false => name.into(),
	}
}

/// The flag spelling of a field name, its underscores as hyphens: `stem_at`
/// as `stem-at`. A key the grammar does not govern is returned as it is.
pub fn flag(name: &str) -> SmolStr {
	match is_valid(name) {
		true => name.replace('_', "-").into(),
		false => name.into(),
	}
}

/// Whether the request `key` names the field `name`: exactly, or either in
/// its flag spelling, which inverts exactly, so a route's `*run-wasm-args`
/// capture names the field `run_wasm_args`.
pub fn same_key(name: &str, key: &str) -> bool {
	// compared char by char, since a route's params are matched by it on
	// every tree rebuild and request
	let unify = |char: char| if char == '-' { '_' } else { char };
	name == key
		|| (name.len() == key.len()
			&& name.chars().map(unify).eq(key.chars().map(unify))
			&& is_valid_chars(name.chars().map(unify)))
}

/// A dotted request path in its flag spelling, ie `stem.stroke-width`.
pub fn flag_path<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
	segments.into_iter().map(flag).collect::<Vec<_>>().join(".")
}

/// Refuse `name` unless it is a field name, naming the nearest that is.
pub fn assert_valid(name: &str) -> Result {
	match is_valid(name) {
		true => Ok(()),
		false => bevybail!(
			"`{name}` is not a field name, which is snake case, ie `{}`",
			nearest(name)
		),
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn grammar() {
		for name in ["x", "stem_at", "tone_2", "a1b2"] {
			field_name_ext::is_valid(name).xpect_true();
		}
		for name in [
			"",
			"stemAt",
			"_stem",
			"stem_",
			"stem__at",
			"2nd",
			"stem-at",
			"stem.height",
			"a[0]",
			"a:",
			"a b",
			"é",
		] {
			field_name_ext::is_valid(name).xpect_false();
		}
	}

	#[crate::test]
	fn flag_spelling_inverts_exactly() {
		field_name_ext::flag("help_format").xpect_eq("help-format");
		field_name_ext::same_key("help_format", "help-format").xpect_true();
		field_name_ext::same_key("help_format", "help_format").xpect_true();
		field_name_ext::same_key("help_format", "helpFormat").xpect_false();
		// data keys match only exactly
		field_name_ext::flag("createdAt").xpect_eq("createdAt");
		field_name_ext::same_key("createdAt", "created-at").xpect_false();
	}
}
