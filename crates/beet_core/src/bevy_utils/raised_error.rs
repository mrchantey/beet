//! An error on its way to the world's handler, the raiser's type erased.

use crate::prelude::*;
use bevy::ecs::error::ErrorContext;
use bevy::ecs::system::Command;
use core::panic::Location;

/// An error raised outside a system, what every `handle_command_error` hands
/// on: the raiser's type is a name here, so the raise is compiled once rather
/// than for each raiser.
pub(crate) struct RaisedError {
	pub err: BevyError,
	/// The type that raised it, ie a hook's component or a task's closure.
	raiser: TypeName,
	/// Where it was raised.
	location: &'static Location<'static>,
}

impl RaisedError {
	/// The error `err`, raised by `F` at `location`.
	pub fn new<F>(
		err: BevyError,
		location: &'static Location<'static>,
	) -> Self {
		Self {
			err,
			raiser: TypeName::of::<F>(),
			location,
		}
	}

	/// Raises it through `world`'s configured error handler.
	pub fn raise(self, world: &World) {
		let Self {
			err,
			raiser,
			location,
		} = self;
		let name = format!("{raiser}\nat {location:?}");
		// under the test runner an error the default handler only logs fails
		// the test that raised it; a panicking one the hook records, a caught
		// task's panic its catch did, and a world with a handler of its own
		// has handled it
		#[cfg(feature = "testing")]
		if matches!(err.severity(), bevy::ecs::error::Severity::Error)
			&& !err.is::<PanicBody>()
			&& !world
				.contains_resource::<bevy::ecs::error::FallbackErrorHandler>()
		{
			PanicContext::record_escaped(FaultBody::new(
				&err,
				raiser.to_string(),
				Some(FileSpan::new_from_location(location)),
			));
		}
		world.fallback_error_handler()(err, ErrorContext::Command {
			name: name.into(),
		});
	}
}

/// Raised where the world drains its queue.
impl Command for RaisedError {
	type Out = ();
	fn apply(self, world: &mut World) { self.raise(world); }
}
