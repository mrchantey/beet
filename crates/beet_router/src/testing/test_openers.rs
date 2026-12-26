//! The openers of the two test subjects, for a suite over a workspace.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// Starts an [`EchoSubject`] and leads to the page beneath this route showing
/// it, ie `echo` to `echo/:key`.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EchoOpen(cx: ActionContext<Request>) -> Result<Response> {
	open_subject::<EchoSubject>(cx).await
}

/// [`EchoOpen`] of a [`PatternSubject`].
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PatternOpen(cx: ActionContext<Request>) -> Result<Response> {
	open_subject::<PatternSubject>(cx).await
}

/// Starts a `T` owned by whoever asked.
async fn open_subject<T: Component + Default>(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let owner = cx
		.input
		.extensions
		.get::<Caller>()
		.cloned()
		.unwrap_or(Caller::Anonymous);
	let key = Rkey::from(Tid::now());
	let page = format!("{}/{key}", cx.input.path_string());
	cx.caller
		.world()
		.with(move |world: &mut World| {
			world.spawn((T::default(), Subject::new(key), SubjectOwner(owner)));
		})
		.await;
	Response::see_other(page).xok()
}
