//! The rule a stored type's def id is computed by, shared by the
//! `LexiconDef` derive, which writes it as a constant, and `beet_core`'s
//! runtime index, which computes it from a registered type's path, so the
//! two never disagree.
//!
//! A def id is the crate's lexicon, `#`, and the type's ident lower camel
//! cased with each type argument's own name after it, shortened when that
//! runs past [`MAX_NAME`]:
//!
//! ```
//! # use beet_core_shared::prelude::*;
//! assert_eq!(
//! 	def_name_ext::def_id("beet_ui", None, "ThemeTones"),
//! 	"org.beet.ui#themeTones"
//! );
//! ```
use alloc::format;
use alloc::string::String;
use alloc::string::ToString;
use heck::ToLowerCamelCase;

/// The longest def name a lexicon allows, ie a name segment of an NSID.
pub const MAX_NAME: usize = 63;

/// The lexicon a crate's types are named under: `authority` when the crate
/// declares one, a `beet_*` crate under `org.beet`, any other under
/// `org.beet.vnd`, the crate's segment its name lowercased with every `_`
/// and `-` dropped, since it is a name segment in a def's lexicon and a
/// domain segment in a collection's, and only lowercase letters and digits
/// are legal and stable in both: `beet_ui` as `org.beet.ui`, `bevy_ecs` as
/// `org.beet.vnd.bevyecs`.
pub fn crate_lexicon(crate_name: &str, authority: Option<&str>) -> String {
	if let Some(authority) = authority {
		return authority.to_string();
	}
	match crate_name.strip_prefix("beet_") {
		Some(rest) => format!("org.beet.{}", segment(rest)),
		None => format!("org.beet.vnd.{}", segment(crate_name)),
	}
}

/// A type's def name from its short type path, ie `Align<GroupSteerAgent>`:
/// its ident lower camel cased, then each type argument's own name with its
/// first letter upper cased, in order and recursively, so
/// `alignGroupSteerAgent`. Every word of the path counts in order, which
/// names a nested argument, a tuple's items and a const's digits alike.
///
/// A name past [`MAX_NAME`] keeps as much of its start as fits beside the
/// hex of its [`stable_u64`](crate::digest_ext::stable_u64), so a deeply
/// generic type still reads by its outer types and is told apart by the rest.
pub fn def_name(short_path: &str) -> String {
	let mut words = short_path
		.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
		.filter(|word| !word.is_empty());
	let mut name = words.next().unwrap_or_default().to_lower_camel_case();
	for word in words {
		let word = word.to_lower_camel_case();
		let mut chars = word.chars();
		if let Some(first) = chars.next() {
			name.extend(first.to_uppercase());
			name.push_str(chars.as_str());
		}
	}
	shorten(name)
}

/// `name` as is when it fits [`MAX_NAME`], otherwise its start and the hex
/// of its digest.
fn shorten(mut name: String) -> String {
	if name.len() <= MAX_NAME {
		return name;
	}
	let hash =
		format!("{:016x}", crate::digest_ext::stable_u64(name.as_bytes()));
	// a letter outside ascii is several bytes
	let mut keep = MAX_NAME - hash.len();
	while !name.is_char_boundary(keep) {
		keep -= 1;
	}
	name.truncate(keep);
	name.push_str(&hash);
	name
}

/// A type's def id, its [`crate_lexicon`] and the [`def_name`] of its short
/// type path joined by `#`.
pub fn def_id(
	crate_name: &str,
	authority: Option<&str>,
	short_path: &str,
) -> String {
	format!(
		"{}#{}",
		crate_lexicon(crate_name, authority),
		def_name(short_path)
	)
}

/// A crate name as one segment, lowercase with no separator.
fn segment(name: &str) -> String {
	name.chars()
		.filter(|ch| *ch != '_' && *ch != '-')
		.flat_map(char::to_lowercase)
		.collect()
}

#[cfg(test)]
mod test {
	use super::*;

	#[test]
	fn names_crates() {
		assert_eq!(crate_lexicon("beet_ui", None), "org.beet.ui");
		assert_eq!(crate_lexicon("beet_foo_bar", None), "org.beet.foobar");
		assert_eq!(crate_lexicon("bevy_ecs", None), "org.beet.vnd.bevyecs");
		assert_eq!(
			crate_lexicon("my_plugin", Some("com.example.plugin")),
			"com.example.plugin"
		);
	}

	#[test]
	fn names_generics() {
		assert_eq!(def_name("QTable"), "qTable");
		assert_eq!(def_name("Align<GroupSteerAgent>"), "alignGroupSteerAgent");
		assert_eq!(def_name("Foo<Bar<Baz>, u64>"), "fooBarBazU64");
		assert_eq!(
			def_id("beet_action", None, "InsertOn<Velocity>"),
			"org.beet.action#insertOnVelocity"
		);
	}

	#[test]
	fn shortens_long_names() {
		let long = "MeshMaterial3d<ExtendedMaterial<StandardMaterial, ForwardDecalMaterialExt>>";
		let name = def_name(long);
		assert_eq!(name.len(), MAX_NAME);
		assert!(
			name.starts_with("meshMaterial3dExtendedMaterialStandardMaterial")
		);
		assert_eq!(name, def_name(long));
		assert_ne!(
			name,
			def_name(
				"MeshMaterial3d<ExtendedMaterial<StandardMaterial, OtherMaterialExt>>"
			)
		);
	}
}
