//! A fault is a panic or an error, each with where it happened.
//!
//! A panicking task raises its [`PanicBody`] through its world's error handler
//! like any other error, so a handler tells the two apart by downcasting:
//!
//! ```
//! # use beet_core::prelude::*;
//! let err = BevyError::error(PanicBody::new("boom", None));
//! FaultBody::new(&err, "example_task", None)
//! 	.xpect_eq(FaultBody::Panic(PanicBody::new("boom", None)));
//! FaultBody::new(&bevyhow!("disk on fire"), "example_task", None)
//! 	.to_string()
//! 	.xpect_contains("error: example_task: disk on fire");
//! ```
use crate::prelude::*;

/// A [`PanicBody`] or an [`ErrorBody`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaultBody {
	/// A panic.
	Panic(PanicBody),
	/// An error raised through a world's error handler.
	Error(ErrorBody),
}

impl FaultBody {
	/// The fault `err` carries, raised by `name` at `location`: the panic a
	/// caught task raised in its place, else the error itself.
	pub fn new(
		err: &BevyError,
		name: impl Into<String>,
		location: Option<FileSpan>,
	) -> Self {
		match err.downcast_ref::<PanicBody>() {
			Some(panic) => Self::Panic(panic.clone()),
			None => Self::Error(ErrorBody {
				name: name.into(),
				message: err.to_string(),
				location,
			}),
		}
	}

	/// Where it happened, if known.
	pub fn location(&self) -> Option<&FileSpan> {
		match self {
			Self::Panic(panic) => panic.location.as_ref(),
			Self::Error(error) => error.location.as_ref(),
		}
	}
}

impl core::fmt::Display for FaultBody {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Panic(panic) => write!(f, "panic: {panic}"),
			Self::Error(error) => write!(f, "error: {error}"),
		}
	}
}

/// A panic's payload and location, as the panic hook captured them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanicBody {
	/// The payload as a string, `None` when it was not one.
	pub payload: Option<String>,
	/// Where it panicked, `None` when the hook was bypassed.
	pub location: Option<FileSpan>,
}

impl PanicBody {
	/// A panic with a string `payload`.
	pub fn new(payload: impl Into<String>, location: Option<FileSpan>) -> Self {
		Self {
			payload: Some(payload.into()),
			location,
		}
	}
}

impl core::fmt::Display for PanicBody {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.payload.as_deref().unwrap_or("opaque panic payload"))?;
		match &self.location {
			Some(location) => write!(f, " at {location}"),
			None => Ok(()),
		}
	}
}

impl core::error::Error for PanicBody {}

/// An error raised through a world's error handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorBody {
	/// What raised it, ie the command or system.
	pub name: String,
	/// The error's message.
	pub message: String,
	/// Where it was raised, `None` for a raise that carries no caller.
	pub location: Option<FileSpan>,
}

impl core::fmt::Display for ErrorBody {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}: {}", self.name, self.message)?;
		match &self.location {
			Some(location) => write!(f, " at {location}"),
			None => Ok(()),
		}
	}
}
