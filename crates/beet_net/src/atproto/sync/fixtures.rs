//! The spaces report's vectors as fixtures of the crate: the reference
//! implementation's (`reference_vectors.json`, generated from the alpha SDK by
//! `.agents/reports/spaces/gen-reference-vectors.mjs`) and STAR's interop
//! fixtures (`star_valid.json`, `star_invalid.json`, from
//! `tangled.org/microcosm.blue/star` at `main`).
use beet_core::prelude::*;

/// The reference implementation's vectors.
pub(crate) fn vectors() -> Value {
	Value::parse_json(include_str!("fixtures/reference_vectors.json")).unwrap()
}

/// STAR's valid archives, each with its decoded metadata and pairs.
pub(crate) fn star_valid() -> Value {
	Value::parse_json(include_str!("fixtures/star_valid.json")).unwrap()
}

/// STAR's invalid archives, each with why.
pub(crate) fn star_invalid() -> Value {
	Value::parse_json(include_str!("fixtures/star_invalid.json")).unwrap()
}

/// Hex of either case as bytes.
pub(crate) fn unhex(text: &str) -> Vec<u8> {
	(0..text.len())
		.step_by(2)
		.map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
		.collect()
}
