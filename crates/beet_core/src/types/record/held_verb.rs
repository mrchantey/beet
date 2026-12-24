//! [`HeldVerb`]: a control shown only to who holds its verb.
use crate::prelude::*;

/// Shows the control it is on only while its user holds `verb` on the
/// record the control acts on, the one [`DeleteRecord`] would reach, or for
/// a create the collection of the list it is within, as the collection's
/// [`Grants`] have it and the package's server last answered its user's
/// roles:
///
/// ```html
/// <button bx:event:click="target.delete_record()" {HeldVerb{verb:RecordVerb::Delete}}>Delete</button>
/// ```
///
/// The control is `hidden` until then, so a page rendered by the package's
/// own process, which knows no user, shows only what `anyone` may do. A
/// record of the user's own is theirs to change, so its controls are always
/// shown. What is shown decides nothing: the server checks each change.
///
/// Kept by `beet_scene`, whose runtime reads the records; one without shows
/// every control.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, NeedsRuntime)]
pub struct HeldVerb {
	/// The verb the control makes.
	pub verb: RecordVerb,
	/// The field it makes it on, any field where absent, for a verb on one.
	#[reflect(default)]
	pub field: Option<SmolStr>,
}

impl HeldVerb {
	/// Shown to who holds `verb`.
	pub fn new(verb: RecordVerb) -> Self { Self { verb, field: None } }

	/// Shown to who holds the verb on `field`.
	pub fn on_field(mut self, field: impl Into<SmolStr>) -> Self {
		self.field = Some(field.into());
		self
	}
}

/// A page holding one boots its runtime at once, which knows its user.
impl NeedsRuntime for HeldVerb {}
