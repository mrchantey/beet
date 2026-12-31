use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A participant in a thread, a person, an agent or the system, all on equal
/// footing: one row of its thread's `actor` table, keyed by its [`ActorId`].
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Hash,
	Serialize,
	Deserialize,
	Reflect,
	Component,
)]
#[reflect(Serialize, Deserialize, Component)]
pub struct ThreadActor {
	/// The row's key, never written in its body, read from the key.
	#[serde(skip_serializing)]
	id: ActorId,
	/// The name of the actor used when building context
	name: String,
	kind: ThreadActorKind,
}

impl ThreadActor {
	/// An actor whose id is its name in kebab-case ([`ActorId::from_name`]).
	///
	/// ## Errors
	///
	/// Errors when nothing of the name can be an id, asking for one.
	pub fn new(name: impl Into<String>, kind: ThreadActorKind) -> Result<Self> {
		let name = name.into();
		Self::new_with_id(ActorId::from_name(&name)?, name, kind).xok()
	}
	/// An actor with an id of its own, where its name gives none or two
	/// actors share a name.
	pub fn new_with_id(
		id: ActorId,
		name: impl Into<String>,
		kind: ThreadActorKind,
	) -> Self {
		Self {
			id,
			name: name.into(),
			kind,
		}
	}
	pub fn system() -> Self {
		Self::new_with_id(ActorId::SYSTEM, "System", ThreadActorKind::System)
	}
	pub fn developer() -> Self {
		Self::new_with_id(
			ActorId::DEVELOPER,
			"Developer",
			ThreadActorKind::Developer,
		)
	}
	pub fn user() -> Self {
		Self::new_with_id(ActorId::USER, "User", ThreadActorKind::User)
	}
	pub fn agent() -> Self {
		Self::new_with_id(ActorId::AGENT, "Agent", ThreadActorKind::Agent)
	}

	pub fn id(&self) -> &ActorId { &self.id }
	pub fn name(&self) -> &str { &self.name }
	pub fn kind(&self) -> ThreadActorKind { self.kind }
}

impl ActorId {
	/// The id of [`ThreadActor::system`].
	pub const SYSTEM: Self = actor_id!("system");
	/// The id of [`ThreadActor::developer`].
	pub const DEVELOPER: Self = actor_id!("developer");
	/// The id of [`ThreadActor::user`].
	pub const USER: Self = actor_id!("user");
	/// The id of [`ThreadActor::agent`].
	pub const AGENT: Self = actor_id!("agent");
}

impl TableStoreRow for ThreadActor {
	fn table_name() -> SmolStr { "actor".into() }
	fn key(&self) -> TableKey { self.id.clone().into() }
	fn from_row(key: &TableKey, mut row: Row) -> Result<Self> {
		row.insert("id", Value::from(key.as_str()));
		row.into_serde()
	}
}

/// The kind of an actor.
///
/// Distinct from [`MessageRole`](crate::o11s::MessageRole) in that
/// [`ThreadActorKind`] is absolute, whereas the difference between
/// `MessageRole::User` and `MessageRole::Assistant` is relative
/// to the agent reading the post.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Serialize,
	Deserialize,
	Reflect,
)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadActorKind {
	/// Posts by this actor will always be treated as [`MessageRole::System`](crate::o11s::MessageRole::System)
	System,
	/// Posts by this actor will always be treated as [`MessageRole::Developer`](crate::o11s::MessageRole::Developer)
	Developer,
	/// Posts by this actor will always be treated as [`MessageRole::User`](crate::o11s::MessageRole::User)
	User,
	/// Posts by this actor may be treated as [`MessageRole::Assistant`](crate::o11s::MessageRole::Assistant) or [`MessageRole::User`](crate::o11s::MessageRole::User),
	/// depending on which agent is reading. The default kind, ie the
	/// common `<CreateActor>` case.
	#[default]
	Agent,
}

impl std::fmt::Display for ThreadActorKind {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			ThreadActorKind::System => write!(f, "system"),
			ThreadActorKind::Developer => write!(f, "developer"),
			ThreadActorKind::User => write!(f, "human"),
			ThreadActorKind::Agent => write!(f, "agent"),
		}
	}
}

impl ThreadActorKind {
	pub fn input_str(&self) -> &'static str {
		match self {
			ThreadActorKind::System => "system",
			ThreadActorKind::Developer => "developer",
			ThreadActorKind::User => "human",
			ThreadActorKind::Agent => "agent",
		}
	}
}
