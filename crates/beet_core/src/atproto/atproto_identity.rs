//! [`AtprotoIdentity`], the account of whoever a document describes.
use crate::prelude::*;

/// The account of the [`Actor`] whose document holds it, for one that has an
/// account:
///
/// ```toml
/// [AtprotoIdentity]
/// handle = "beetmania.beet.org"
/// did = "did:plc:7bxw2ljdoqcny4rio7oiqsru"
/// ```
///
/// The did is who they are and the handle the name it is known by, which may
/// move. It says nothing of how a package signs in as them, which its
/// `<AtprotoAccount actor="actors/beetmania.md"/>` does.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Component, Reflect, LexiconDef)]
#[reflect(Component, LexiconDef)]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Frontmatter))]
pub struct AtprotoIdentity {
	/// The name the account is known by, ie `beetmania.beet.org`.
	pub handle: SmolStr,
	/// The account's permanent identity.
	pub did: Did,
}

impl AtprotoIdentity {
	/// The account `did`, known as `handle`.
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
