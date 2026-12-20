//! [`TunnelReport`], the audit of one connection to a forward proxy.

use crate::prelude::*;
use beet_core::prelude::*;
use core::fmt;

/// What became of one connection to a [`ForwardProxy`], logged as one
/// structured event as it ends, so a proxy's log is the audit of every host
/// it reached and every request it refused.
///
/// The event is `info!` with the fields `client`, `host`, `port`, `outcome`,
/// `client_to_target`, `target_to_client` and `detail`.
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct TunnelReport {
	/// Who the client is, once admitted.
	client: Option<TunnelClient>,
	/// The host the request named, once its head parsed.
	host: Option<SmolStr>,
	/// The port the request named, once its head parsed.
	port: Option<u16>,
	/// How the connection ended.
	outcome: TunnelOutcome,
	/// Bytes written to the target.
	client_to_target: u64,
	/// Bytes written to the client.
	target_to_client: u64,
	/// Why a tunnel broke or a refusal was made, ie the dial's error.
	detail: Option<String>,
}

impl TunnelReport {
	/// A report of a connection that has not yet sent its head.
	pub(super) fn new() -> Self {
		Self {
			client: None,
			host: None,
			port: None,
			outcome: TunnelOutcome::BadRequest,
			client_to_target: 0,
			target_to_client: 0,
			detail: None,
		}
	}

	pub(super) fn set_target(&mut self, target: &ConnectTarget) {
		self.host = Some(target.host().clone());
		self.port = Some(target.port());
	}

	pub(super) fn set_client(&mut self, client: TunnelClient) {
		self.client = Some(client);
	}

	pub(super) fn set_bytes(
		&mut self,
		client_to_target: u64,
		target_to_client: u64,
	) {
		self.client_to_target = client_to_target;
		self.target_to_client = target_to_client;
	}

	pub(super) fn end(
		mut self,
		outcome: TunnelOutcome,
		detail: Option<String>,
	) -> Self {
		self.outcome = outcome;
		self.detail = detail;
		self
	}

	/// Write the report to the log.
	pub fn log(&self) {
		info!(
			client = %self
				.client
				.as_ref()
				.map(ToString::to_string)
				.unwrap_or_default(),
			host = self.host.as_deref().unwrap_or_default(),
			port = self.port.unwrap_or_default(),
			outcome = %self.outcome,
			client_to_target = self.client_to_target,
			target_to_client = self.target_to_client,
			detail = self.detail.as_deref().unwrap_or_default(),
			"proxy tunnel"
		);
	}
}

/// How a connection to a [`ForwardProxy`] ended: tunneled, or refused with
/// the status its [`status`](Self::status) names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelOutcome {
	/// Tunneled until both sides closed, or until one failed, the report's
	/// detail saying how.
	Tunneled,
	/// The head was malformed, or the client left before sending it: `400`.
	BadRequest,
	/// The head did not arrive in time: `408`.
	TimedOut,
	/// The head ran past [`ConnectHead::MAX_LEN`]: `431`.
	HeadTooLarge,
	/// Not a CONNECT: `405`.
	MethodNotAllowed,
	/// No valid credential: `407` with a fresh challenge.
	Unauthorized,
	/// The decider refused the target, or it is on a private network:
	/// `403`.
	Forbidden,
	/// Every tunnel is taken: `503`.
	OverLimit,
	/// The target could not be reached: `502`.
	DialFailed,
}

impl TunnelOutcome {
	/// The status the client was answered.
	pub fn status(&self) -> StatusCode {
		match self {
			Self::Tunneled => StatusCode::OK,
			Self::BadRequest => StatusCode::BAD_REQUEST,
			Self::TimedOut => StatusCode::REQUEST_TIMEOUT,
			Self::HeadTooLarge => StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
			Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
			Self::Unauthorized => StatusCode::PROXY_AUTHENTICATION_REQUIRED,
			Self::Forbidden => StatusCode::FORBIDDEN,
			Self::OverLimit => StatusCode::SERVICE_UNAVAILABLE,
			Self::DialFailed => StatusCode::BAD_GATEWAY,
		}
	}
}

impl fmt::Display for TunnelOutcome {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Tunneled => f.write_str("tunneled"),
			refusal => {
				let status = refusal.status();
				write!(f, "refused {} {}", status.as_u16(), status.message())
			}
		}
	}
}
