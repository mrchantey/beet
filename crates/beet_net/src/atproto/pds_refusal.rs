//! [`PdsRefusal`]: what a PDS says no with, by the protocol's own names.
use crate::prelude::*;
use beet_core::prelude::*;

/// A call or a write a PDS refuses, carrying the error name the protocol
/// gives it, ie `SpaceNotFound`, so whatever serves the refusal answers it
/// as it was meant and never reads it out of a message.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{name}: {message}")]
pub struct PdsRefusal {
	/// The status it is answered with.
	pub status: StatusCode,
	/// The protocol's name for it.
	pub name: SmolStr,
	/// Why, for whoever asked, so never where in the code.
	pub message: String,
	/// Headers its answer carries, ie the nonce to ask again with.
	pub headers: Vec<(SmolStr, SmolStr)>,
}

impl PdsRefusal {
	/// A refusal answered `400`, as most are.
	pub fn new(name: impl Into<SmolStr>, message: impl Into<String>) -> Self {
		Self {
			status: StatusCode::BAD_REQUEST,
			name: name.into(),
			message: BevyhowError::unlocated(&message.into()),
			headers: Vec::new(),
		}
	}

	/// A request that makes no sense.
	pub fn invalid(message: impl Into<String>) -> Self {
		Self::new("InvalidRequest", message)
	}

	/// The caller is not who they must be, answered `401`.
	pub fn unauthorized(
		name: impl Into<SmolStr>,
		message: impl Into<String>,
	) -> Self {
		Self::new(name, message).with_status(StatusCode::UNAUTHORIZED)
	}

	/// The caller may not, answered `403`.
	pub fn forbidden(
		name: impl Into<SmolStr>,
		message: impl Into<String>,
	) -> Self {
		Self::new(name, message).with_status(StatusCode::FORBIDDEN)
	}

	/// This refusal answered `status`.
	pub fn with_status(mut self, status: StatusCode) -> Self {
		self.status = status;
		self
	}

	/// This refusal carrying a header too.
	pub fn with_header(
		mut self,
		name: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.headers.push((name.into(), value.into()));
		self
	}

	/// The refusal `err` carries, if it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }

	/// Whether `err` is the refusal `name`.
	pub fn is(err: &BevyError, name: &str) -> bool {
		Self::of(err).is_some_and(|refusal| refusal.name == name)
	}
}
