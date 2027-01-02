//! [`UserRequest`]: what a runtime itself asks its user, a yes or a no.
use beet_core::prelude::*;

/// Something a runtime asks its user about what is theirs, a component on the
/// entity it concerns until they answer: shown over the page on every surface
/// by a prompt the runtime draws (`beet_ui`'s `RequestPrompt`), never by a
/// package, and never authored nor reflected, so no document raises one nor
/// answers it.
pub trait UserRequest: 'static + Send + Sync + Component {
	/// The class its prompt carries.
	const CLASS: &'static str;
	/// The button agreeing to it, in words.
	const AGREE: &'static str;
	/// The button declining it, in words.
	const DECLINE: &'static str;
	/// [`AGREE`](Self::AGREE), or as this one of its kind has it.
	fn agree_words(&self) -> &'static str { Self::AGREE }
	/// [`DECLINE`](Self::DECLINE), or as this one of its kind has it.
	fn decline_words(&self) -> &'static str { Self::DECLINE }
	/// The request as the user reads it.
	fn summary(&self) -> String;
	/// The user agreed: act on it, removing the request from `entity` once
	/// done.
	fn agree(entity: &mut EntityCommands);
	/// The user declined: remove the request from `entity`, with whatever
	/// must be remembered of it.
	fn decline(entity: &mut EntityCommands);
}
