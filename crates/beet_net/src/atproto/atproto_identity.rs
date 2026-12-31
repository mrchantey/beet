//! [`AtprotoIdentity`]: which atproto account an actor is.
use beet_core::prelude::*;

/// Which atproto account an actor document's person, agent or group is, in
/// its frontmatter:
///
/// ```toml
/// title = "Beetmania"
///
/// [AtprotoIdentity]
/// handle = "beetmania.beet.org"
/// did = "did:plc:7bxw2ljdoqcny4rio7oiqsru"
/// ```
///
/// The did is the identity and the handle the name it is known by; a handle
/// can move, so every address written names the did. A did has no default, so
/// neither has an identity.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, LexiconDef)]
pub struct AtprotoIdentity {
	/// The name the account is known by, ie `beetlover.beet.org`.
	pub handle: SmolStr,
	/// The account's permanent identity.
	pub did: Did,
}

impl AtprotoIdentity {
	/// The account `handle` known by `did`.
	pub fn new(handle: impl Into<SmolStr>, did: Did) -> Self {
		Self {
			handle: handle.into(),
			did,
		}
	}

	/// The authority the handle names, itself reversed, ie
	/// `org.beet.beetmania`: what the account's collections are named under.
	pub fn authority(&self) -> String {
		self.handle.split('.').rev().collect::<Vec<_>>().join(".")
	}
}
