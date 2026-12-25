//! Bevy-compatible error macros similar to `anyhow`.
//!
//! This module provides [`bevyhow!`](crate::bevyhow) and [`bevybail!`](crate::bevybail)
//! macros for creating errors compatible with Bevy's [`BevyError`] type.

use crate::prelude::*;
use alloc::string::String;
use alloc::sync::Arc;
use bevy::prelude::BevyError;

/// A [`Clone`] [`BevyError`], shared behind an [`Arc`].
///
/// `BevyError` is not `Clone`, so it cannot live in a type that must itself be
/// `Clone`, nor be handed to more than one owner. `CloneError` wraps it in an
/// `Arc` so the same error can be cloned freely and shared across consumers.
///
/// For example the template build path carries one failure to three places at
/// once: the [`TemplateError`](crate::prelude::TemplateError) component, the
/// [`Ready`](crate::prelude::Ready) event, and the `spawn_template`
/// return. That is only possible because the error is cloneable here.
#[derive(Clone)]
pub struct CloneError(pub Arc<BevyError>);

/// Transparent, so the error reads the same cloned or not (see
/// [`ErrorReport`]).
impl core::fmt::Debug for CloneError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		core::fmt::Debug::fmt(&*self.0, f)
	}
}

impl CloneError {
	/// Wrap an error so it can be cloned across the build error path.
	pub fn new(error: impl Into<BevyError>) -> Self {
		Self(Arc::new(error.into()))
	}

	/// The `E` that `error` is, itself or shared as a [`CloneError`], which a
	/// plain `downcast_ref` stops at.
	pub fn find<E: core::error::Error + 'static>(
		error: &BevyError,
	) -> Option<&E> {
		error.downcast_ref::<E>().or_else(|| {
			error
				.downcast_ref::<Self>()
				.and_then(|shared| Self::find(&shared.0))
		})
	}
}

impl core::ops::Deref for CloneError {
	type Target = BevyError;
	fn deref(&self) -> &BevyError { &self.0 }
}

impl core::fmt::Display for CloneError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.0)
	}
}

impl core::error::Error for CloneError {}

impl From<BevyError> for CloneError {
	fn from(error: BevyError) -> Self { Self::new(error) }
}

/// Collapse several errors into one.
///
/// A fan-out that can fail in more than one place (a set of concurrently driven
/// tasks, a validation pass) owes its caller every failure, not just the first.
#[extend::ext(name = CollapseErrors)]
pub impl Vec<BevyError> {
	/// One error passes through unchanged; several join their messages into a
	/// single bulleted error.
	fn collapse(mut self) -> BevyError {
		match self.len() {
			0 => bevyhow!("no errors to collapse"),
			1 => self.remove(0),
			count => self
				.iter()
				.map(|err| alloc::format!("- {err}"))
				.collect::<Vec<_>>()
				.join("\n")
				.xmap(|list| bevyhow!("{count} errors:\n{list}")),
		}
	}
}

/// Trait for converting a value or Result into a `Result`.
pub trait IntoResult<T = (), E = BevyError> {
	/// Converts this value into a `Result`.
	fn into_result(self) -> Result<T, E>;
}
impl<T, E> IntoResult<T, E> for T {
	fn into_result(self) -> Result<T, E> { self.xok() }
}
impl<T, E> IntoResult<T, E> for Result<T, E> {
	fn into_result(self) -> Result<T, E> { self }
}

/// Intermediary type for converting formatted strings to [`BevyError`].
///
/// This type implements [`core::error::Error`] and can be converted into a
/// [`BevyError`] for use in Bevy systems.
pub struct BevyhowError {
	/// The error message
	pub message: String,
	/// The location where the error was created, captured using `#[track_caller]`.
	pub location: &'static core::panic::Location<'static>,
}

impl BevyhowError {
	/// Creates a new error from any string-like type.
	#[track_caller]
	pub fn new(msg: impl Into<String>) -> Self {
		BevyhowError {
			message: msg.into(),
			location: core::panic::Location::caller(),
		}
	}

	/// `text`, made of the messages of errors, without the line each says its
	/// [`location`](Self::location) on: what may be told to someone who only
	/// called.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let err = bevyhow!("reading: {}", bevyhow!("no such file"));
	/// BevyhowError::unlocated(&err.to_string()).xpect_eq("reading: no such file");
	/// ```
	pub fn unlocated(text: &str) -> String {
		let is_location = |line: &str| {
			line.strip_prefix("  at ").is_some_and(|place| {
				let mut parts = place.trim_end().rsplitn(3, ':');
				let mut is_number = || {
					parts.next().is_some_and(|part| part.parse::<u32>().is_ok())
				};
				is_number()
					&& is_number() && parts
					.next()
					.is_some_and(|file| file.ends_with(".rs"))
			})
		};
		text.split('\n')
			.filter(|line| !is_location(line))
			.collect::<Vec<_>>()
			.join("\n")
			.trim_end()
			.into()
	}

	/// Converts this error into a [`BevyError`].
	pub fn into_bevy(self) -> BevyError { self.into() }
}

impl core::error::Error for BevyhowError {}

impl core::fmt::Display for BevyhowError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}\n  at {}", self.message, self.location)
	}
}

impl core::fmt::Debug for BevyhowError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}\n\tat {}", self.message, self.location)
	}
}

/// Creates a [`BevyError`](bevy::ecs::error::BevyError) with formatted arguments.
///
/// This is similar to [`anyhow::anyhow!`] but produces a Bevy-compatible error type.
///
/// # Examples
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::ecs::error::BevyError;
/// let err: BevyError = bevyhow!("something went wrong");
/// let err: BevyError = bevyhow!("failed with code {}", 42);
/// ```
#[macro_export]
macro_rules! bevyhow {
		($($arg:tt)*) => {
			$crate::prelude::BevyhowError::new($crate::_alloc::format!($($arg)*)).into_bevy()
		};
}

/// Early returns with a [`BevyError`](bevy::ecs::error::BevyError).
///
/// This is similar to [`anyhow::bail!`] but produces a Bevy-compatible error type.
///
/// # Examples
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::prelude::*;
/// fn validate(value: i32) -> Result {
///     if value < 0 {
///         bevybail!("value must be non-negative, got {}", value);
///     }
///     Ok(())
/// }
/// ```
#[macro_export]
macro_rules! bevybail {
	($($arg:tt)*) => {
		return Err($crate::prelude::BevyhowError::new($crate::_alloc::format!($($arg)*)).into_bevy())
	};
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::ecs::error::BevyError;

	#[crate::test]
	fn works() {
		let foo = 1;
		let bar = 2;
		let a: BevyError = bevyhow!("literal");
		let b: BevyError = bevyhow!("fmt literal inline {foo}{bar}");
		let c: BevyError = bevyhow!("fmt literal {}{}", 1, 2);
		a.to_string().xpect_starts_with("literal\n");
		b.to_string().xpect_starts_with("fmt literal inline 12\n");
		c.to_string().xpect_starts_with("fmt literal 12\n");

		let a = || -> Result {
			bevybail!("literal");
		};
		let b = || -> Result {
			bevybail!("fmt literal inline {foo}{bar}");
		};
		let c = || -> Result {
			bevybail!("fmt literal {}{}", 1, 2);
		};

		a().unwrap_err().to_string().xpect_starts_with("literal\n");
		b().unwrap_err()
			.to_string()
			.xpect_starts_with("fmt literal inline 12\n");
		c().unwrap_err()
			.to_string()
			.xpect_starts_with("fmt literal 12\n");
	}

	#[crate::test]
	fn collapse_keeps_every_message() {
		vec![bevyhow!("alone")]
			.collapse()
			.to_string()
			.xpect_starts_with("alone\n");
		vec![bevyhow!("first"), bevyhow!("second")]
			.collapse()
			.to_string()
			.xpect_contains("2 errors:")
			.xpect_contains("first")
			.xpect_contains("second");
	}
}
