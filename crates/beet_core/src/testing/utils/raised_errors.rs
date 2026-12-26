//! Errors a test expects raised through a world's error handler.
use crate::prelude::*;
use bevy::ecs::error::BevyError;
use bevy::ecs::error::ErrorContext;
use bevy::ecs::error::FallbackErrorHandler;
use std::sync::Mutex;

/// Every fault [`RaisedErrors`] recorded, with the test it was raised in.
static RAISED: Mutex<Vec<(Option<TestScope>, FaultBody)>> =
	Mutex::new(Vec::new());

/// The errors a test expects a world to raise through its error handler.
///
/// [`record`](Self::record) installs a handler keeping each error rather than
/// panicking on it, so the runner does not fail the test for an error it
/// asserts, and [`take`](Self::take) answers those the calling test raised,
/// a caught task's panic as a [`FaultBody::Panic`].
/// The handler is a bare fn pointer with nowhere to capture, so the errors
/// land in one store, sorted by [`TestScope`].
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// RaisedErrors::record(&mut world);
/// world.handle_command_error::<()>(bevyhow!("disk on fire"));
/// RaisedErrors::take().xfmt_debug().xpect_contains("disk on fire");
/// ```
pub struct RaisedErrors;

impl RaisedErrors {
	/// Record every error `world` raises through its handler.
	///
	/// An error is attributed to the test on the thread raising it, so under
	/// `bevy_multithreaded` the schedules `world` holds now run single
	/// threaded, a system's error raised on the test's thread rather than an
	/// executor's, where no test would take it.
	pub fn record(world: &mut World) {
		world.insert_resource(FallbackErrorHandler(Self::handle));
		#[cfg(feature = "bevy_multithreaded")]
		world.force_single_threaded_schedules();
	}

	/// The errors raised in the calling test since its last take, oldest
	/// first.
	pub fn take() -> Vec<FaultBody> {
		let scope = TestScope::current();
		let mut raised = RAISED
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let (taken, kept) = core::mem::take(&mut *raised)
			.into_iter()
			.partition::<Vec<_>, _>(|(raised_in, _)| *raised_in == scope);
		*raised = kept;
		taken.into_iter().map(|(_, fault)| fault).collect()
	}

	/// [`take`](Self::take) the one fault raised, however often, as its
	/// message.
	///
	/// ## Panics
	///
	/// Panics where none was raised, or two that differ.
	#[track_caller]
	pub fn take_one() -> String {
		let mut messages = Self::take()
			.into_iter()
			.map(|fault| match fault {
				FaultBody::Error(error) => error.message,
				FaultBody::Panic(panic) => panic.to_string(),
			})
			.collect::<Vec<_>>();
		messages.dedup();
		match messages.as_slice() {
			[message] => message.clone(),
			messages => panic!("expected one error raised, found {messages:?}"),
		}
	}

	/// Keep `err`, attributed to the test it was raised in.
	fn handle(err: BevyError, cx: ErrorContext) {
		let fault = FaultBody::new(&err, cx.name().to_string(), None);
		RAISED
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner)
			.push((TestScope::current(), fault));
	}
}
