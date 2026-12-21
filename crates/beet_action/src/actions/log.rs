//! Debug logging leaf action.
use crate::prelude::*;
use beet_core::prelude::*;

/// Logs a message when called, then returns [`Outcome::PASS`].
///
/// With a `message` it logs that string, otherwise it names the caller: its
/// [`Name`] when it has one, else its entity id. A `value` follows it, read at
/// call time, so a scene logs live state by binding it, ie a component on a
/// named entity:
///
/// ```bsx
/// <Log message="pose" value=$entity:robot/RobotPose/>
/// ```
///
/// Logs at info level via the `log` crate, visible on every platform.
///
/// # Example
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # let mut world = AsyncPlugin::world();
/// world.spawn(Log::new("running..."));
/// ```
#[action]
#[derive(Debug, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn Log(
	/// The message to log; absent names the caller instead.
	#[field]
	message: Option<SmolStr>,
	/// A value logged after the message, usually a binding.
	#[field]
	value: Option<Value>,
	cx: ActionContext,
) -> Result<Outcome> {
	let head = match message {
		Some(message) => message.to_string(),
		None => match cx.caller.get(|name: &Name| name.to_string()).await {
			Ok(name) => format!("Running: {name}"),
			Err(_) => format!("Running: {}", cx.id()),
		},
	};
	match value {
		Some(value) => info!("{head}: {value}"),
		None => info!("{head}"),
	}
	Outcome::PASS.xok()
}

impl Log {
	/// Log a fixed message.
	pub fn new(message: impl Into<SmolStr>) -> Self {
		Self {
			message: Some(message.into()),
			value: None,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[beet_core::test]
	async fn message_passes() {
		AsyncPlugin::world()
			.spawn(Log::new("hello"))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}

	/// Fields are read off the caller at call time, so a component removed out
	/// from under its own action fails loudly naming the type, never silently
	/// logging a default.
	#[beet_core::test]
	async fn missing_component_errors() {
		let mut world = AsyncPlugin::world();
		let entity = world.spawn(Log::new("hello")).id();
		world.entity_mut(entity).remove::<Log>();
		world
			.entity_mut(entity)
			.call::<(), Outcome>(())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Log");
	}

	#[beet_core::test]
	async fn name_passes() {
		AsyncPlugin::world()
			.spawn((Name::new("root"), Log::default()))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}
}
