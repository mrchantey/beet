//! [`RunScript`] and [`OnEvent`]: a script as data.
use crate::prelude::*;
use bevy::reflect::CreateTypeData;

/// A type that runs the program of the `<script>` it is on itself, so no browser
/// does: registered as type data (`#[reflect(RunsScript)]`), by which a compile
/// tells it from a script of the page.
pub trait RunsScript {}

/// The type data of [`RunsScript`].
#[derive(Debug, Clone, Copy)]
pub struct ReflectRunsScript;

impl<T: RunsScript> CreateTypeData<T> for ReflectRunsScript {
	fn create_type_data(_input: ()) -> Self { Self }
}

/// A script: its program is the concatenation of its own [`Value`] and every
/// descendant's, depth first, self first, stopping at a descendant carrying
/// its own `RunScript` ([`ElementTextQuery::script_source`]). A javascript
/// document is one entity carrying it with its source as its `Value`, and in
/// markup `<RunScript>` is a raw-text element like `<script>`, its body the
/// source.
///
/// Data alone: `beet_action`'s scripting makes it a behavior-tree leaf,
/// and with it the `world` bridge a script reaches the world through, so a
/// binary without scripting still loads and saves a scene holding one. A
/// script is behavior and not content, so it is [`NotRendered`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, RunsScript)]
#[require(NotRendered)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct RunScript;

impl RunsScript for RunScript {}

/// Names the event a script answers: the child a `bx:event:<event>="source"`
/// directive lowers to, carrying [`RunScript`] and the source as its
/// [`Value`], so a saved document keeps its handlers. The plugin owning the
/// event runs it when the event reaches the child's parent; an event no
/// plugin owns leaves it inert.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default, RunsScript)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[require(RunScript)]
pub struct OnEvent {
	/// The event name, ie `click` for `bx:event:click`.
	pub event: SmolStr,
}

impl RunsScript for OnEvent {}

/// An event script runs beside a runtime, a thin one serving a `click`.
#[cfg(feature = "serde")]
impl NeedsRuntime for OnEvent {
	fn need(&self) -> RuntimeNeed {
		match self.event.as_str() {
			Self::CLICK => RuntimeNeed::thin(BootPolicy::Immediate),
			_ => RuntimeNeed::full(BootPolicy::Immediate),
		}
	}
}

impl OnEvent {
	/// A press of the element, by a pointer or a key.
	pub const CLICK: &'static str = "click";
	/// A form sent, its script reading each named field as `input.values`.
	pub const SUBMIT: &'static str = "submit";

	/// Answer the event named `event`.
	pub fn new(event: impl Into<SmolStr>) -> Self {
		Self {
			event: event.into(),
		}
	}
}
