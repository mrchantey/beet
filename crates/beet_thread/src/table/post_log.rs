//! Log posts: what happened to a thread rather than what was said in it.
//!
//! A log is content like any other ([`PostContent`]), a component of its own.
//! Any crate adds one by implementing that trait and it needs no
//! registration: a model reads a join ([`SessionOpened`]), an edit
//! ([`PostEdited`]) and a deletion ([`PostDeleted`]) as notes and no other
//! log of these ([`ThreadRecords::model_posts`]), and a view renders one
//! it knows its own way and any other by its name.
use crate::prelude::*;
use beet_core::prelude::*;

/// The log of a person turning voice on, authored by them: a model reads
/// nothing of it and a view shows it as a divider. Voice is the
/// [`realtime`](crate::realtime) module's.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct VoiceOpened {}

impl PostContent for VoiceOpened {}

/// The log of a person turning voice off, authored by them, read as
/// [`VoiceOpened`] is.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct VoiceClosed {}

impl PostContent for VoiceClosed {}

/// The log of an agent's voice connection closing and opening again, on its
/// compacted context or after the connection dropped, authored by the agent,
/// so the person hears the pause explained: read as [`VoiceOpened`] is.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct VoiceReconnecting {}

impl PostContent for VoiceReconnecting {}

/// The log of a model refusing partway through its response and another
/// answering in its place, authored by their agent: a view shows it as a
/// divider, and the provider that changed them has it back
/// ([`Self::replay`]), no other model reading it.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct ModelChanged {
	/// The model that refused.
	pub from: SmolStr,
	/// The model writing what follows.
	pub to: SmolStr,
	/// What the provider needs to have it back.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub replay: Option<PostReplay>,
}

impl PostContent for ModelChanged {}
