//! `<AnswersFromElsewhere/>`: a tool whose answers hold a stranger's words.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// Middleware saying a tool's answers hold words from outside the thread, ie a
/// web page's or a message's, so each is a post from elsewhere
/// ([`Post::origin`]) as a chat product's message is.
///
/// An agent acts on what it has read, so from the first such answer on no
/// consent given always stands in the thread: every permission is asked for each
/// time ([`AskPermission`]), whichever tool it is for. An error counts as an
/// answer, since one may quote what it read.
///
/// ```bsx
/// <Route path="read-mail" {(ReadMail, AnswersFromElsewhere)}/>
/// ```
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn AnswersFromElsewhere(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (request, next) = cx.input;
	let Some(call) = AgentCall::of(&request).cloned() else {
		return next.call(request).await;
	};
	let mut response = match next.call(request).await {
		Ok(response) => response,
		Err(err) => err.into(),
	};
	response.parts.extensions.insert(AnswerOrigin::new(&call));
	response.xok()
}

/// Among a response's extensions, the [`Post::origin`] of the output it becomes.
#[derive(Debug, Clone)]
pub(crate) struct AnswerOrigin(SmolStr);

impl AnswerOrigin {
	/// The call itself, unique to what it answers.
	fn new(call: &AgentCall) -> Self {
		let call = call.call();
		Self(
			format!(
				"{}:{}",
				FunctionToolDefinition::decode_name(call.name()),
				call.post()
			)
			.into(),
		)
	}

	/// The origin `response` carries, `None` for an answer of the thread's own.
	pub(crate) fn of(response: &Response) -> Option<SmolStr> {
		response
			.parts
			.extensions
			.get::<Self>()
			.map(|origin| origin.0.clone())
	}
}
