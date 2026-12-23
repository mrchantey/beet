//! [`ArrivedBy`]: how a request reached the process answering it.
use beet_core::prelude::*;

/// How a request reached the process answering it, a field of its parts
/// ([`RequestParts::arrived_by`](crate::prelude::RequestParts::arrived_by))
/// so a handler rebuilding a request from them keeps it.
///
/// The process's own word: never sent, and never read off a header. What a
/// route refuses a stranger reads it beside who a middleware said is asking
/// ([`Requester::is_stranger`](crate::prelude::Requester::is_stranger)).
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// Request::get("/").arrived_by().xpect_eq(ArrivedBy::InProcess);
/// Request::from_cli_str("deploy").arrived_by().xpect_eq(ArrivedBy::CommandLine);
/// Arrival::now().stamp(Request::get("/")).arrived_by().xpect_eq(ArrivedBy::Server);
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash, Default)]
pub enum ArrivedBy {
	/// Built by code running here, ie a schedule, a page's own navigation on
	/// this machine or an agent's tool.
	#[default]
	InProcess,
	/// Typed on the command line, or written as one, ie a repl's line.
	CommandLine,
	/// Accepted by a server listening here, whoever its client: over http, a
	/// socket or an ssh session, from this machine too.
	Server,
}
