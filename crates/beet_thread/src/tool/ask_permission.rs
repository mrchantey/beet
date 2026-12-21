//! `<AskPermission/>`: an actor of the thread consents before an agent's
//! tool runs.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// Middleware putting a permission to the actors of the thread before each
/// call of a tool at or beneath it runs, the words defined in the
/// [`table`](crate::table) module docs, "Choices".
///
/// ```bsx
/// <CreateActor name="Coder" kind="Agent" {ModelStreamer{provider:OpenAi}}>
/// 	<Router {AskPermission}><StoreToolset/></Router>
/// </CreateActor>
/// ```
///
/// The permission is a [`Choice`] about the call's post, offering every
/// [`Consent`], and the call waits for its answer from any window: allowed
/// it runs, rejected it answers a `403` the agent reads as its output. A
/// consent given always answers every later call of the same tool in the
/// thread without asking ([`ThreadRecords::standing_consent`]). A request no
/// agent's call made, ie another actor's own through the url space,
/// passes unasked.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn AskPermission(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (request, next) = cx.input;
	let Some(call) = request.extensions.get::<OwnedFunctionCall>().cloned()
	else {
		return next.call(request).await;
	};
	let tool = call.name().to_string();
	let path = FunctionToolDefinition::decode_name(call.name());
	let standing = cx
		.caller
		.with_state::<ThreadRecordsQuery, _>(move |entity, query| {
			query
				.records(entity)
				.map(|records| records.standing_consent(&tool))
		})
		.await??;
	let consent = match standing {
		Some(consent) => consent,
		None => {
			let option = Choice::permission(&path)
				.put(&cx.caller, Some(call.post()))
				.await?;
			Consent::ALL
				.into_iter()
				.find(|consent| consent.as_str() == option)
				.ok_or_else(|| {
					bevyhow!(
						"the permission for `{path}` has no option `{option}`"
					)
				})?
		}
	};
	match consent.allows() {
		true => next.call(request).await,
		false => Err(HttpError::new(
			StatusCode::FORBIDDEN,
			format!("permission for this call of `{path}` was refused"),
		)
		.into()),
	}
}
