//! Log lines for the terminal UI: [`OnLogMessage`] and the
//! [`DebugActionPlugin`] that writes them.
use crate::beet::prelude::*;
use beet_core::prelude::*;
use std::borrow::Cow;

/// A line of agent or action output for the terminal UI.
///
/// Uses the [`MessageReader`] pattern rather than observers so log lines stay
/// in emission order. Rendering concerns, ie colors, belong to the consumer.
#[derive(Debug, Message)]
pub struct OnLogMessage {
	/// The message text to display.
	pub msg: Cow<'static, str>,
}

impl OnLogMessage {
	/// A log line.
	pub fn new(msg: impl Into<Cow<'static, str>>) -> Self {
		Self { msg: msg.into() }
	}

	/// Logs the message at debug level and returns self for chaining.
	pub fn and_log(self) -> Self {
		debug!("{}", self.msg);
		self
	}
}

/// Registers [`OnLogMessage`], echoing each `UserMessage` into it with `ml`.
///
/// Insert the [`DebugRunning`] resource to additionally log every
/// [`Running`] entity each frame, useful for tracing long-running actions.
#[derive(Debug, Default, Clone)]
pub struct DebugActionPlugin;

impl Plugin for DebugActionPlugin {
	fn build(&self, app: &mut App) {
		app.add_message::<OnLogMessage>()
			.register_type::<DebugRunning>()
			.add_systems(Update, log_running);
		#[cfg(feature = "ml")]
		app.add_observer(log_user_message);
	}
}

/// Opt-in resource enabling per-frame logging of [`Running`] entities.
#[derive(Debug, Default, Clone, Resource, Reflect)]
#[reflect(Resource)]
pub struct DebugRunning;

/// Observer: the user's line, echoed into the log.
#[cfg(feature = "ml")]
fn log_user_message(ev: On<UserMessage>, mut out: MessageWriter<OnLogMessage>) {
	out.write(OnLogMessage::new(format!("User: {}", ev.event().0)).and_log());
}

/// Logs each [`Running`] entity every frame while [`DebugRunning`] exists.
fn log_running(
	_gate: When<Res<DebugRunning>>,
	query: Populated<(Entity, Option<&Name>), With<Running>>,
	mut out: MessageWriter<OnLogMessage>,
) {
	for (entity, name) in query.iter() {
		let name = name
			.map(|name| name.to_string())
			.unwrap_or_else(|| entity.to_string());
		out.write(OnLogMessage::new(format!("Running: {name}")).and_log());
	}
}
