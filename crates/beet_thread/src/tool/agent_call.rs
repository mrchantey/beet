//! [`AgentCall`]: the agent's tool call a request serves.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// The tool call a request serves and the agent making it, among the
/// request's [`extensions`](Request::extensions) so middleware and a route
/// tell an agent's call from anyone else's, ie [`AskPermission`]. A
/// [`RouteTool`] forwards it, so a route of the surrounding url space knows
/// it too.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_thread::prelude::*;
/// AgentCall::of(&Request::get("eval/grade")).is_none().xpect_true();
/// ```
#[derive(Debug, Clone, Get)]
pub struct AgentCall {
	/// The agent's behavior entity.
	agent: Entity,
	/// The call.
	call: OwnedFunctionCall,
}

impl AgentCall {
	pub fn new(agent: Entity, call: OwnedFunctionCall) -> Self {
		Self { agent, call }
	}

	/// `request` serving this call.
	pub fn stamp(self, mut request: Request) -> Request {
		request.extensions.insert(MadeByAgent);
		request.extensions.insert(self);
		request
	}

	/// The call `request` serves, `None` where no agent made it.
	pub fn of(request: &Request) -> Option<&Self> {
		request.extensions.get::<Self>()
	}
}
