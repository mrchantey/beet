//! [`Actor`], who a document describes.
use crate::prelude::*;

/// Marks a document as describing somebody who can do things: a person, an
/// agent or a group. Whatever credits, assigns or invites one names the
/// document by its path, ie `actors/ada.md`, never the name it goes by, so a
/// new name shows everywhere at once.
///
/// It says only what they are. Their name, description and picture are the
/// document's own metadata, their account is an [`AtprotoIdentity`], and the
/// document's body says what they can do:
///
/// ```toml
/// title = "Ada Lovelace"
/// description = "Writes programs for engines nobody has built."
///
/// [Actor]
/// kind = "person"
/// ```
///
/// It has no default, since a document saying nothing of who it describes
/// describes nobody.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Component, Reflect, LexiconDef,
)]
#[reflect(Component, LexiconDef)]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Frontmatter))]
pub struct Actor {
	/// What they are, by variant name in any case, ie `kind = "person"`.
	pub kind: ActorKind,
}

impl Actor {
	/// A person.
	pub const PERSON: Self = Self {
		kind: ActorKind::Person,
	};
	/// An agent.
	pub const AGENT: Self = Self {
		kind: ActorKind::Agent,
	};
	/// A group.
	pub const GROUP: Self = Self {
		kind: ActorKind::Group,
	};
}

/// What an [`Actor`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ActorKind {
	/// Somebody who reads and decides in their own time.
	Person,
	/// A model or a harness, whose document is its definition.
	Agent,
	/// Several actors under one name, ie an organization or a publication.
	Group,
}
